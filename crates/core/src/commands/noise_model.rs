//! `psf-guard noise-model`: download Seiza's noise model, its sharpen
//! model and ONNX Runtime to this computer, or show what is installed. A
//! worker computer has no Settings page, so this command is how it gets
//! the models; a server can use it too.

use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::PathBuf;

use crate::remote_work::noise_model::{install, Config, Model, SeizaEngine};
use clap::Subcommand;

pub fn run(action: NoiseModelAction) -> Result<()> {
    match action {
        NoiseModelAction::Download {
            skip_runtime,
            skip_model,
            sharpen_model,
            force,
        } => {
            let models = [
                (!skip_model).then_some(Model::Noise),
                sharpen_model.then_some(Model::Sharpen),
            ];
            download(!skip_runtime, models.into_iter().flatten().collect(), force)
        }
        NoiseModelAction::Status { onnxruntime } => {
            status(&Config::new(onnxruntime.map(PathBuf::from), true));
            Ok(())
        }
    }
}

fn download(runtime: bool, models: Vec<Model>, force: bool) -> Result<()> {
    let config = Config::new(None, true);
    println!("Downloading to {}", config.folder.display());
    let report = |step: install::Step| {
        match (step.bytes_done, step.bytes_total) {
            (Some(done), Some(total)) if total > 0 => print!(
                "\r{} {:.0} of {:.0} MB",
                step.message,
                done as f64 / 1_048_576.0,
                total as f64 / 1_048_576.0
            ),
            _ => print!("\n{}", step.message),
        }
        let _ = std::io::stdout().flush();
    };
    let ended = tokio::runtime::Runtime::new()?.block_on(async {
        if runtime {
            let installed = install::download_runtime(&config, force, &report).await?;
            println!("\nONNX Runtime is at {}", installed.library.display());
        }
        for model in models {
            let name = install::download_model(&config, model, &report).await?;
            println!("\nInstalled the {} {name}", model.noun());
        }
        Ok::<(), String>(())
    });
    println!();
    ended.map_err(|error| anyhow!(error))?;
    status(&config);
    println!("Restart the worker, or the server, on this computer to offer what was installed.");
    Ok(())
}

/// Print what is installed. Opens ONNX Runtime when its library is on disk.
fn status(config: &Config) {
    let installed = SeizaEngine::new(config.clone()).installed();
    println!("Folder: {}", installed.folder);
    match (
        &installed.runtime_version,
        &installed.runtime_path,
        &installed.runtime_problem,
    ) {
        (Some(version), Some(path), _) => println!("ONNX Runtime {version} at {path}"),
        (_, _, Some(problem)) => println!("ONNX Runtime: {problem}"),
        _ => println!("ONNX Runtime: not installed"),
    }
    let label = |model: Model| match model {
        Model::Noise => "Noise model",
        Model::Sharpen => "Sharpen model",
        Model::Starless => "Star removal model",
    };
    // The star removal model is PSF Studio's: PSF Guard neither downloads
    // nor runs it.
    for model in Model::IN_PSF_GUARD {
        let (label, state) = (label(model), installed.state(model));
        match (&state.model, &state.problem) {
            (Some(name), None) => println!("{label}: {name}"),
            (Some(name), Some(problem)) => println!("{label}: {name} ({problem})"),
            (None, problem) => {
                println!("{label}: {}", problem.as_deref().unwrap_or("not installed"))
            }
        }
    }
    for line in &installed.backends {
        match (&line.unavailable, line.automatic) {
            (None, _) if line.by_setting => println!(
                "  {:<14} available: used when \"Use the GPU and Neural Engine together\" is on \
                 (a worker's --both-engines)",
                line.backend
            ),
            (None, true) => println!("  {:<14} available", line.backend),
            (None, false) => println!(
                "  {:<14} available, but not used: Seiza has not measured it on this hardware",
                line.backend
            ),
            (Some(reason), _) => println!("  {:<14} {reason}", line.backend),
        }
    }
    for model in Model::IN_PSF_GUARD {
        match (installed.state(model).identity, model) {
            (Some(identity), _) => println!(
                "This computer runs {}",
                crate::remote_work::noise_model::display_version(&identity.version())
            ),
            (None, Model::Noise) => println!(
                "This computer cannot run the noise model yet. Run `psf-guard noise-model \
                 download`."
            ),
            (None, Model::Sharpen) => println!(
                "This computer cannot run the sharpen model yet. Run `psf-guard noise-model \
                 download --sharpen-model`."
            ),
            (None, Model::Starless) => {}
        }
    }
}

/// What `psf-guard noise-model` does.
#[derive(Subcommand, Debug)]
pub enum NoiseModelAction {
    /// Download ONNX Runtime and the latest noise model to this computer,
    /// and with `--sharpen-model` the latest sharpen model.
    Download {
        /// Leave out ONNX Runtime, such as when you installed one yourself
        /// and gave the worker its path.
        #[arg(long)]
        skip_runtime: bool,
        /// Leave out the noise model.
        #[arg(long)]
        skip_model: bool,
        /// Download the latest sharpen model too: about 1 GB.
        #[arg(long)]
        sharpen_model: bool,
        /// Download ONNX Runtime again when this release is installed
        /// already.
        #[arg(long)]
        force: bool,
    },
    /// Show what is installed on this computer and which models it runs.
    Status {
        /// The library of an ONNX Runtime you installed, or the folder
        /// that contains it, in place of the downloaded one.
        #[arg(long, value_name = "PATH")]
        onnxruntime: Option<String>,
    },
}
