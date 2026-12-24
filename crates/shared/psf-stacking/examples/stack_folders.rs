//! Stack folders of frames from the command line, as PSF Studio does for a
//! picture from light frames.
//!
//! ```text
//! cargo run --release -p psf-stacking --example stack_folders -- \
//!     WORKSPACE [--target NAME] [--panel NAME]... [--together] \
//!     [--calibration auto|on|off] FOLDER...
//! ```
//!
//! `--panel`, given for each panel, stacks a mosaic. `--together` stacks the
//! lights of all telescopes as one stack, in place of fusing.
//!
//! `WORKSPACE` is the folder the index, the masters, the stacks and their
//! checkpoints are kept in. Running it again adds new frames to the stacks.

use psf_stacking::concurrency::Stop;
use psf_stacking::telescopes::Telescopes;
use psf_stacking::workspace::{display_target, scan, Request, RunOptions, Workspace};
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let mut arguments = std::env::args().skip(1);
    let workspace = arguments
        .next()
        .ok_or("usage: stack_folders WORKSPACE [--target NAME] [--panel NAME]... [--together] [--calibration MODE] FOLDER...")?;
    let mut request = Request::default();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--target" => request.target = arguments.next(),
            "--panel" => request.panels.extend(arguments.next()),
            "--together" => request.stacking.telescopes = Telescopes::Together,
            "--calibration" => {
                let mode = arguments.next().unwrap_or_default();
                request.calibration = serde_json::from_value(serde_json::Value::String(mode))
                    .map_err(|error| format!("--calibration is auto, on or off: {error}"))?;
            }
            _ => request.inputs.push(PathBuf::from(argument)),
        }
    }
    let stop = Stop::new();
    let found = scan(&request.inputs, &stop, &mut |_, _| {});
    for target in found.targets() {
        println!(
            "{}: {} light frames",
            display_target(&target.name),
            target.frames()
        );
        for channel in &target.channels {
            println!(
                "  {}: {} frames, {:.0} s",
                channel.filter.as_deref().unwrap_or("no filter"),
                channel.frames,
                channel.exposure_seconds
            );
            for telescope in &channel.telescopes {
                println!("    from {telescope}");
            }
        }
    }
    println!(
        "calibration: {:?}; unreadable {}; other {}; set aside {}",
        found.calibration_counts(),
        found.unreadable.len(),
        found.other,
        found.set_aside
    );
    let started = std::time::Instant::now();
    let outcome =
        Workspace::at(workspace).run(&request, RunOptions::default(), &stop, &mut |report| {
            if let Some(line) = report.sentence() {
                println!("[{:7.1}s] {line}", started.elapsed().as_secs_f64())
            }
        })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&outcome).map_err(|error| error.to_string())?
    );
    Ok(())
}
