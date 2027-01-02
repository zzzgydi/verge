//! [INPUT]: 依赖 Windows SDK 的 fxc.exe（GPUI_FXC_PATH、PATH 或注册表里最新的 SDK）
//! [OUTPUT]: 提供 release 构建的着色器字节码 OUT_DIR/shaders_bytes.rs（每个入口一对 *_VERTEX_BYTES、*_FRAGMENT_BYTES）
//! [POS]: gpui-pre-windows 的构建脚本。debug 不预编，directx_renderer 在运行时编同一批入口。[bees] 另编 backdrop.hlsl 的四对入口，
//!        与 compile_bees_shaders 登记的八张 .hlsl 的二十四个入口（含 Path 批次复制回帧用的 path_resolve_vertex、[bees] 像素化图片的一对、[bees] 牌的特效 fx.hlsl 的一对、[cell] 贴边流光 edge_aura.hlsl 的一对与 [cell] 粉尘溶解 dust.hlsl 的一对）
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

fn main() {
    #[cfg(target_os = "windows")]
    {
        // Compile HLSL shaders
        #[cfg(not(debug_assertions))]
        compile_shaders();
    }
}

#[cfg(all(target_os = "windows", not(debug_assertions)))]
mod shader_compilation {
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
        process::{self, Command},
    };

    pub fn compile_shaders() {
        let shader_path =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/shaders.hlsl");
        let out_dir = std::env::var("OUT_DIR").unwrap();

        println!("cargo:rerun-if-changed={}", shader_path.display());

        // Check if fxc.exe is available
        let fxc_path = find_fxc_compiler();

        // Define all modules
        let modules = [
            "quad",
            "shadow",
            "path_rasterization",
            "path_sprite",
            "underline",
            "monochrome_sprite",
            "subpixel_sprite",
            "polychrome_sprite",
            "surface_underlay",
        ];

        let rust_binding_path = format!("{}/shaders_bytes.rs", out_dir);
        if Path::new(&rust_binding_path).exists() {
            fs::remove_file(&rust_binding_path)
                .expect("Failed to remove existing Rust binding file");
        }
        for module in modules {
            compile_shader_for_module(
                module,
                &out_dir,
                &fxc_path,
                shader_path.to_str().unwrap(),
                &rust_binding_path,
            );
        }

        // [bees] backdrop 模糊与玻璃高光：backdrop.hlsl 以 #include 取 shaders.hlsl
        {
            let shader_path = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
                .join("src/backdrop.hlsl");
            println!("cargo:rerun-if-changed={}", shader_path.display());
            for module in [
                "backdrop_downsample",
                "backdrop_gaussian",
                "backdrop_composite",
                "glass_light",
            ] {
                compile_shader_for_module(
                    module,
                    &out_dir,
                    &fxc_path,
                    shader_path.to_str().unwrap(),
                    &rust_binding_path,
                );
            }
        }

        {
            let shader_path = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
                .join("src/color_text_raster.hlsl");
            compile_shader_for_module(
                "emoji_rasterization",
                &out_dir,
                &fxc_path,
                shader_path.to_str().unwrap(),
                &rust_binding_path,
            );
        }

        // [bees] Metal 独有图元的四张 .hlsl
        compile_bees_shaders(&out_dir, &fxc_path);
    }

    /// [bees] 三角网、粒子、地形与通行证舞台的着色器：按（文件、入口、目标）逐个编，
    /// 生成 OUT_DIR/bees_shaders_bytes.rs：每个入口一个字节常量，加一个按名查的 bees_shader_bytes（directx_renderer/bees.rs 读它）
    fn compile_bees_shaders(out_dir: &str, fxc_path: &str) {
        const ENTRIES: [(&str, &str, &str); 24] = [
            ("mesh.hlsl", "mesh_vertex", "vs_4_1"),
            ("mesh.hlsl", "mesh_fragment", "ps_4_1"),
            ("mesh.hlsl", "mesh_resolve_vertex", "vs_4_1"),
            ("mesh.hlsl", "mesh_resolve_fragment", "ps_4_1"),
            ("mesh.hlsl", "path_resolve_vertex", "vs_4_1"),
            ("particles.hlsl", "particle_vertex", "vs_4_1"),
            ("particles.hlsl", "particle_fragment", "ps_4_1"),
            ("terrain.hlsl", "terrain_vertex", "vs_4_1"),
            ("terrain.hlsl", "terrain_fragment", "ps_4_1"),
            ("pass_stage.hlsl", "pass_backdrop_vertex", "vs_4_1"),
            ("pass_stage.hlsl", "pass_backdrop_fragment", "ps_4_1"),
            ("pass_stage.hlsl", "pass_card_vertex", "vs_4_1"),
            ("pass_stage.hlsl", "pass_card_fragment", "ps_4_1"),
            ("pass_stage.hlsl", "pass_glass_fragment", "ps_4_1"),
            ("pass_stage.hlsl", "pass_particle_vertex", "vs_4_1"),
            ("pass_stage.hlsl", "pass_particle_fragment", "ps_4_1"),
            // [bees] 像素化图片
            ("pixel_image.hlsl", "pixel_image_vertex", "vs_4_1"),
            ("pixel_image.hlsl", "pixel_image_fragment", "ps_4_1"),
            // [bees] 牌的特效
            ("fx.hlsl", "fx_vertex", "vs_4_1"),
            ("fx.hlsl", "fx_fragment", "ps_4_1"),
            // [cell] 浮卡的贴边流光
            ("edge_aura.hlsl", "edge_aura_vertex", "vs_4_1"),
            ("edge_aura.hlsl", "edge_aura_fragment", "ps_4_1"),
            // [cell] 粉尘溶解（无状态解析式实例粒）
            ("dust.hlsl", "dust_quad_vertex", "vs_4_1"),
            ("dust.hlsl", "dust_quad_fragment", "ps_4_1"),
        ];
        let src = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src");
        let binding_path = format!("{}/bees_shaders_bytes.rs", out_dir);
        if Path::new(&binding_path).exists() {
            fs::remove_file(&binding_path).expect("Failed to remove existing bees binding file");
        }
        let mut lookup = String::from("fn bees_shader_bytes(entry: &str) -> Option<&'static [u8]> {\n    match entry {\n");
        for (file, entry, target) in ENTRIES {
            let shader_path = src.join(file);
            println!("cargo:rerun-if-changed={}", shader_path.display());
            let output_file = format!("{}/bees_{}.h", out_dir, entry);
            let const_name = format!("{}_BYTES", entry.to_uppercase());
            compile_shader_impl(fxc_path, entry, &output_file, &const_name, shader_path.to_str().unwrap(), target);
            generate_rust_binding(&const_name, &output_file, &binding_path);
            lookup.push_str(&format!("        \"{entry}\" => Some({const_name}),\n"));
        }
        lookup.push_str("        _ => None,\n    }\n}\n");
        fs::OpenOptions::new()
            .append(true)
            .open(&binding_path)
            .and_then(|mut file| file.write_all(lookup.as_bytes()))
            .expect("Failed to write bees binding file");
    }

    /// Locate `binary` in the newest installed Windows SDK.
    pub fn find_latest_windows_sdk_binary(
        binary: &str,
    ) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
        let key = windows_registry::LOCAL_MACHINE
            .open("SOFTWARE\\WOW6432Node\\Microsoft\\Microsoft SDKs\\Windows\\v10.0")?;

        let install_folder: String = key.get_string("InstallationFolder")?; // "C:\Program Files (x86)\Windows Kits\10\"
        let install_folder_bin = Path::new(&install_folder).join("bin");

        let mut versions: Vec<_> = std::fs::read_dir(&install_folder_bin)?
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();

        versions.sort_by_key(|s| {
            s.split('.')
                .filter_map(|p| p.parse().ok())
                .collect::<Vec<u32>>()
        });

        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => Err(format!(
                "Unsupported architecture: {}",
                std::env::consts::ARCH
            ))?,
        };

        if let Some(highest_version) = versions.last() {
            return Ok(Some(
                install_folder_bin
                    .join(highest_version)
                    .join(arch)
                    .join(binary),
            ));
        }

        Ok(None)
    }

    /// You can set the `GPUI_FXC_PATH` environment variable to specify the path to the fxc.exe compiler.
    fn find_fxc_compiler() -> String {
        // Check environment variable
        if let Ok(path) = std::env::var("GPUI_FXC_PATH")
            && Path::new(&path).exists()
        {
            return path;
        }

        // Try to find in PATH
        // NOTE: This has to be `where.exe` on Windows, not `where`, it must be ended with `.exe`
        if let Ok(output) = std::process::Command::new("where.exe")
            .arg("fxc.exe")
            .output()
            && output.status.success()
        {
            let path = String::from_utf8_lossy(&output.stdout);
            return path.trim().to_string();
        }

        if let Ok(Some(path)) = find_latest_windows_sdk_binary("fxc.exe") {
            return path.to_string_lossy().into_owned();
        }

        panic!("Failed to find fxc.exe");
    }

    fn compile_shader_for_module(
        module: &str,
        out_dir: &str,
        fxc_path: &str,
        shader_path: &str,
        rust_binding_path: &str,
    ) {
        // Compile vertex shader
        let output_file = format!("{}/{}_vs.h", out_dir, module);
        let const_name = format!("{}_VERTEX_BYTES", module.to_uppercase());
        compile_shader_impl(
            fxc_path,
            &format!("{module}_vertex"),
            &output_file,
            &const_name,
            shader_path,
            "vs_4_1",
        );
        generate_rust_binding(&const_name, &output_file, rust_binding_path);

        // Compile fragment shader
        let output_file = format!("{}/{}_ps.h", out_dir, module);
        let const_name = format!("{}_FRAGMENT_BYTES", module.to_uppercase());
        compile_shader_impl(
            fxc_path,
            &format!("{module}_fragment"),
            &output_file,
            &const_name,
            shader_path,
            "ps_4_1",
        );
        generate_rust_binding(&const_name, &output_file, rust_binding_path);
    }

    fn compile_shader_impl(
        fxc_path: &str,
        entry_point: &str,
        output_path: &str,
        var_name: &str,
        shader_path: &str,
        target: &str,
    ) {
        let output = Command::new(fxc_path)
            .args([
                "/T",
                target,
                "/E",
                entry_point,
                "/Fh",
                output_path,
                "/Vn",
                var_name,
                "/O3",
                shader_path,
            ])
            .output();

        match output {
            Ok(result) => {
                if result.status.success() {
                    return;
                }
                println!(
                    "cargo::error=Shader compilation failed for {}:\n{}",
                    entry_point,
                    String::from_utf8_lossy(&result.stderr)
                );
                process::exit(1);
            }
            Err(e) => {
                println!("cargo::error=Failed to run fxc for {}: {}", entry_point, e);
                process::exit(1);
            }
        }
    }

    fn generate_rust_binding(const_name: &str, head_file: &str, output_path: &str) {
        let header_content = fs::read_to_string(head_file).expect("Failed to read header file");
        let const_definition = {
            let global_var_start = header_content.find("const BYTE").unwrap();
            let global_var = &header_content[global_var_start..];
            let equal = global_var.find('=').unwrap();
            global_var[equal + 1..].trim()
        };
        let rust_binding = format!(
            "const {}: &[u8] = &{}\n",
            const_name,
            const_definition.replace('{', "[").replace('}', "]")
        );
        let mut options = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(output_path)
            .expect("Failed to open Rust binding file");
        options
            .write_all(rust_binding.as_bytes())
            .expect("Failed to write Rust binding file");
    }
}

#[cfg(all(target_os = "windows", not(debug_assertions)))]
use shader_compilation::compile_shaders;
