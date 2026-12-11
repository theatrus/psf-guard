#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! A GPUI window hosting the tiled wgpu canvas of the PSF-Studio spike.
//!
//! GPUI draws the panel and receives all input. Seiza draws the canvas with
//! wgpu, into a native view on macOS and as an image in GPUI on Windows.
//!
//! Run with `--bench <file>` to play the scripted measurement and write its
//! results as JSON.

// The document model, shared with PSF Guard through `psf-studio-core`, so
// the two programs read and write the same documents and stores.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_core::{image_steps, studio as studio_model};

#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod bench;
/// What the canvas draws, and the Seiza picture it becomes.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::canvas;
/// The Color mixer and Color grading steps' settings.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::color_steps;
/// Planes worked out from the whole image while a person edits.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod derived;
/// The histogram of the finished picture.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod histogram;
/// The White balance, Unsharp mask, Glow, Color noise reduction, Local histogram
/// equalization and Compress highlights steps'
/// settings.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::detail_steps;
/// The Multiscale HDR and HDR to SDR steps' settings.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::multiscale_step;
/// The output stretches of the combined picture.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::output_stretch;
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod store_tiles;
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod studio;
/// The Tone curve step's settings, and what its editor does to them.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::tone_curve_step;
/// The Tone and color step's settings.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
use psf_studio_scene::tone_step;

#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn main() {
    let mut arguments = std::env::args().skip(1).peekable();
    #[cfg(not(target_os = "macos"))]
    if arguments
        .peek()
        .is_some_and(|argument| argument == "--open-link")
    {
        open_windows_link(arguments.skip(1));
        return;
    }
    // A Linux desktop starts Studio with the link alone, as its .desktop
    // file's `%u`.
    #[cfg(target_os = "linux")]
    if arguments
        .peek()
        .is_some_and(|argument| argument.starts_with("psf-studio://"))
    {
        open_windows_link(arguments);
        return;
    }
    let mut options = studio::Options::default();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--bench" => options.bench_output = arguments.next().map(Into::into),
            "--no-vsync" => options.vsync = false,
            "--no-control" => options.control = false,
            "--open" => options.open = arguments.next().map(Into::into),
            // The generated example in place of a picture, to try Studio
            // with no stacks at hand.
            "--example" => options.example = true,
            "--document" => options.document = arguments.next().map(Into::into),
            "--make-store" => {
                // Writes part of the synthetic document to a tile store and
                // exits: something to open with --open.
                let path: std::path::PathBuf = arguments.next().unwrap_or_default().into();
                let mut size = |default: usize| {
                    arguments
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(default)
                };
                let (width, height) = (size(12_000), size(8000));
                let started = std::time::Instant::now();
                match store_tiles::write_synthetic_store(&path, width, height) {
                    Ok(()) => println!(
                        "wrote {} in {:.1} s",
                        path.display(),
                        started.elapsed().as_secs_f64()
                    ),
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--output" => options.output = arguments.next().unwrap_or_default(),
            "--capture" => options.capture_prefix = arguments.next().map(Into::into),
            "--parity-report" => options.parity_report = arguments.next().map(Into::into),
            "--frames" => {
                options.bench_frames = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(options.bench_frames);
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }
    studio::run(options);
}

/// The protocol handler accepts exactly one link. It never reads Studio's CLI flags.
#[cfg(not(target_os = "macos"))]
fn protocol_link(mut args: impl Iterator<Item = String>) -> Option<String> {
    let link = args.next()?;
    (link.starts_with("psf-studio://") && args.next().is_none()).then_some(link)
}

#[cfg(not(target_os = "macos"))]
fn open_windows_link(args: impl Iterator<Item = String>) {
    let Some(link) = protocol_link(args) else {
        eprintln!("Expected one psf-studio:// link after --open-link.");
        std::process::exit(2);
    };
    studio::queue_link(link);
    studio::run(studio::Options::default());
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::protocol_link;

    #[cfg(windows)]
    #[test]
    fn windows_executable_embeds_the_icon_used_by_gpui() {
        use windows_sys::Win32::{
            System::LibraryLoader::FindResourceW, UI::WindowsAndMessaging::RT_GROUP_ICON,
        };

        // SAFETY: A null module searches this executable. Windows interprets
        // the small pointer values as resource identifiers.
        let icon = unsafe { FindResourceW(std::ptr::null_mut(), 1 as _, RT_GROUP_ICON) };
        assert!(!icon.is_null(), "missing Windows icon resource 1");
    }

    #[test]
    fn protocol_handler_rejects_extra_arguments() {
        let link = "psf-studio://open?server=http%3A%2F%2Flocalhost&db=local&project=1&target=2";
        assert_eq!(
            protocol_link([link.to_owned()].into_iter()).as_deref(),
            Some(link)
        );
        assert_eq!(
            protocol_link([link, "--make-store"].map(str::to_owned).into_iter()),
            None
        );
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn main() {
    eprintln!("PSF Studio runs on macOS, Windows and Linux.");
    std::process::exit(1);
}
