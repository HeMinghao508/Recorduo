//! First-run archives. The release manifest and these pins are checked together.
use super::{FilePin, Package};
pub(super) const VERSION: &str = "ffmpeg-9.1-skia-3.119.4";
pub(super) const PACKAGES: [Package; 2] = [
    Package {
        name: "FFmpeg",
        folder: "ffmpeg",
        url: "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip",
        size: 119_467_219,
        sha: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
        files: &[
            FilePin {
                entry: "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe",
                size: 110_590_976,
                sha: "ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07",
            },
            FilePin {
                entry: "ffmpeg-9.1-essentials_build/bin/ffprobe.exe",
                size: 110_374_912,
                sha: "df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08",
            },
            FilePin {
                entry: "ffmpeg-9.1-essentials_build/LICENSE",
                size: 35_147,
                sha: "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
            },
            FilePin {
                entry: "ffmpeg-9.1-essentials_build/README.txt",
                size: 43_002,
                sha: "693a04eb542211fceb84169b073578311c0fed751d716ff90806e0818c71e780",
            },
        ],
    },
    Package {
        name: "SkiaSharp",
        folder: "SceneCompat",
        url: "https://api.nuget.org/v3-flatcontainer/skiasharp.nativeassets.win32/3.119.4/skiasharp.nativeassets.win32.3.119.4.nupkg",
        size: 76_963_437,
        sha: "5a5698b1b4e1fdc9ffe9868df6874db5fa69f21a4de76ba71a01a542e9b43391",
        files: &[FilePin {
            entry: "runtimes/win-x64/native/libSkiaSharp.dll",
            size: 11_628_896,
            sha: "7dec3ba900ab353491e6446f0083739924c6f8dd668832e2f09d38ebffdbbe1c",
        }],
    },
];
