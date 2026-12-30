//! Decode entries as streams into numbered files in a fresh, private directory.
//! Never call unpack/extract, restore modes, or join a decoded path.
use super::*;
use std::collections::HashSet;

const EXTRAS: &[&str] = &[
    "LICENSE",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    "verge.svg",
];

pub(super) fn extract(file: File, dir: &Path, asset: &str) -> io::Result<()> {
    let mut bundle = Bundle {
        prefix: asset.split_once('.').unwrap().0,
        dir,
        remaining: MAX_BYTES,
        seen: HashSet::new(),
    };
    #[cfg(unix)]
    {
        // Raw mode rejects PAX overrides, GNU long links and sparse records.
        let gz = flate2::read::GzDecoder::new(file);
        let mut archive = tar::Archive::new(gz.take(MAX_BYTES + 64 * 1024));
        for entry in archive.entries()?.raw(true) {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            if !(kind.is_dir() || kind.is_file()) || entry.header().link_name_bytes().is_some() {
                return Err(invalid("unsupported tar entry"));
            }
            let name = entry.path_bytes().into_owned();
            bundle.accept(&name, kind.is_dir(), entry.size(), &mut entry)?;
        }
        // Read the gzip trailer as well. Ignore only the final tar zero blocks.
        let mut tail = Vec::new();
        archive.into_inner().take(65537).read_to_end(&mut tail)?;
        if tail.len() > 65536 || tail.iter().any(|byte| *byte != 0) {
            return Err(invalid("unexpected data following release archive"));
        }
    }
    #[cfg(windows)]
    {
        let mut zip = zip::ZipArchive::new(file)?;
        if zip.len() > 20 || zip.has_duplicate_names() || zip.has_overlapping_entries()? {
            return Err(invalid("invalid zip directory"));
        }
        zip.validate_header_consistency()?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let kind = entry.unix_mode().unwrap_or_default() & 0o170000;
            let directory = entry.is_dir();
            if entry.is_symlink()
                || entry.encrypted()
                || (kind != 0 && kind != if directory { 0o040000 } else { 0o100000 })
            {
                return Err(invalid("unsupported zip entry"));
            }
            let name = entry.name_raw().to_vec();
            bundle.accept(&name, directory, entry.size(), &mut entry)?;
        }
    }
    if !FILES.iter().all(|name| bundle.seen.contains(*name)) {
        return Err(invalid("release is missing a managed file"));
    }
    #[cfg(target_os = "linux")]
    for (index, name) in FILES.iter().enumerate() {
        if is_binary(name) {
            let mut header = [0; 20];
            File::open(dir.join(format!("new-{index}")))?.read_exact(&mut header)?;
            if !linux::valid_elf(&header) {
                return Err(invalid("expected a native ELF64 executable"));
            }
        }
    }
    let checksum = fs::read_to_string(dir.join("new-4"))?;
    if checksum.trim() != hash_file(&dir.join("new-3"))? {
        return Err(invalid("bundled helper checksum mismatch"));
    }
    Ok(())
}

struct Bundle<'a> {
    prefix: &'a str,
    dir: &'a Path,
    remaining: u64,
    seen: HashSet<String>,
}

impl Bundle<'_> {
    fn accept(
        &mut self,
        raw: &[u8],
        directory: bool,
        size: u64,
        data: impl Read,
    ) -> io::Result<()> {
        let path = std::str::from_utf8(raw).map_err(|_| invalid("invalid release filename"))?;
        // Windows PowerShell Compress-Archive emits backslashes.
        #[cfg(windows)]
        let path = path.replace('\\', "/");
        let name = path
            .strip_prefix(self.prefix)
            .and_then(|rest| {
                if rest.is_empty() {
                    Some("")
                } else {
                    rest.strip_prefix('/')
                }
            })
            .ok_or_else(|| invalid("unexpected release root"))?;
        if directory {
            let dir = name.strip_suffix('/').unwrap_or(name);
            if size != 0
                || !matches!(dir, "" | "helper" | "sidecar" | "bin")
                || !self.seen.insert(dir.to_owned())
            {
                return Err(invalid("invalid release directory"));
            }
            return Ok(());
        }
        self.remaining = self
            .remaining
            .checked_sub(size)
            .ok_or_else(|| invalid("release exceeds the extraction limit"))?;
        if !self.seen.insert(name.to_owned()) {
            return Err(invalid("duplicate release filename"));
        }
        if EXTRAS.contains(&name) && size < 4 * 1024 * 1024 {
            // Documentation and the installation icon are not updated in place.
            if io::copy(&mut data.take(size + 1), &mut io::sink())? != size {
                return Err(invalid("release file size mismatch"));
            }
            return Ok(());
        }
        let index = FILES
            .iter()
            .position(|file| *file == name)
            .ok_or_else(|| invalid("unexpected release file"))?;
        if !is_binary(name) && size > 1024 * 1024 {
            return Err(invalid("oversized release metadata"));
        }
        write_new(
            &self.dir.join(format!("new-{index}")),
            data,
            size,
            is_binary(name),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_exact_release_paths_and_rejects_duplicates_and_oversized_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut bundle = Bundle {
            prefix: "release",
            dir: tmp.path(),
            remaining: MAX_BYTES,
            seen: HashSet::new(),
        };
        let bytes = &b"x"[..];
        for name in [
            "../release/LICENSE",
            "release/../outside",
            "release//LICENSE",
            "release/a/../LICENSE",
            "release/C:ads",
            "release/bin/personal",
            "release/LICENSE:stream",
            "release/README.md\0",
            "/release/LICENSE",
            "other/LICENSE",
        ] {
            assert!(
                bundle.accept(name.as_bytes(), false, 1, bytes).is_err(),
                "{name}"
            );
        }
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
        let name = format!("release/{}", FILES[0]);
        bundle.accept(name.as_bytes(), false, 1, bytes).unwrap();
        assert!(bundle.accept(name.as_bytes(), false, 1, bytes).is_err());
        let name = format!("release/{}", FILES[1]);
        assert!(
            bundle
                .accept(name.as_bytes(), false, MAX_BYTES + 1, bytes)
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn tar_rejects_links_before_opening_a_destination() {
        for kind in [tar::EntryType::Symlink, tar::EntryType::Link] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("tar.gz");
            let gz = flate2::write::GzEncoder::new(
                File::create_new(&path).unwrap(),
                flate2::Compression::fast(),
            );
            let mut builder = tar::Builder::new(gz);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(0);
            builder
                .append_link(&mut header, format!("release/{MAIN}"), "../../outside")
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap();
            let err =
                extract(File::open(&path).unwrap(), dir.path(), "release.tar.gz").unwrap_err();
            assert_eq!(err.to_string(), "unsupported tar entry");
        }
    }

    #[cfg(windows)]
    #[test]
    fn zip_rejects_links_and_path_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.zip");
        let mut zip = zip::ZipWriter::new(File::create_new(&path).unwrap());
        zip.add_symlink(
            format!("release/{MAIN}"),
            "../outside",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        drop(zip.finish().unwrap());
        assert!(extract(File::open(&path).unwrap(), dir.path(), "release.zip").is_err());
        let mut bundle = Bundle {
            prefix: "release",
            dir: dir.path(),
            remaining: MAX_BYTES,
            seen: HashSet::new(),
        };
        let bytes = &b"x"[..];
        bundle
            .accept(b"release\\sidecar\\manifest.json", false, 1, bytes)
            .unwrap();
        assert!(
            bundle
                .accept(b"release/sidecar/manifest.json", false, 1, bytes)
                .is_err()
        );
    }
}
