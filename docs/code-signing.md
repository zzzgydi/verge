# Code signing policy

**Windows releases are currently unsigned.** Windows may show “Unknown publisher”. A product name or a version in file properties does not authenticate the publisher. Verge has not received a SignPath Foundation certificate or approval to use its signing service.

## Check a download

Get Verge from [GitHub Releases](https://github.com/zzzgydi/verge/releases) or the [official website](https://useverge.app/en/). Compare the SHA-256 digest of the downloaded file with the matching checksum on the release page. In PowerShell, for example, run `Get-FileHash .\Verge-windows-arm64.zip -Algorithm SHA256`. Stop if the values differ. A checksum detects changes to a file but cannot establish who published it.

For a signed Windows executable, open **Properties → Digital Signatures** and check the signer and signature status. Check the release notes for the signing status of each build. The app updater's manifest signature and macOS Developer ID signing are separate from Windows Authenticode.

## Responsibility and approval

[zzzgydi](https://github.com/zzzgydi) is the maintainer, committer, reviewer of external changes and release approver. These roles currently belong to one person. External contributions require review. Signing will require multi-factor authentication for repository and signing access, a verifiable build from a reviewed release tag, and manual approval of each signing request.

## Scope

The planned Windows signing scope covers the Verge desktop executable, privileged helper and Setup installer. The portable ZIP contains the executables. [Mihomo](https://github.com/MetaCubeX/mihomo) and [Verge Tap](https://github.com/zzzgydi/verge-tap) ship from separately versioned releases with pinned hashes. A signature on the installer would not certify those files individually.

If a signer is introduced, we will publish its name, scope and verification instructions here and in the release notes before distributing signed builds.

Read the [desktop privacy policy](https://useverge.app/en/desktop-privacy/). Report unexpected signatures or mismatched files through [private security reporting](https://github.com/zzzgydi/verge/security/advisories/new).
