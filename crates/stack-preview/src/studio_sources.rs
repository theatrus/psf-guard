//! A PSF-Studio document's sources: PSF Guard's channel stacks.
//!
//! PSF Guard stacks each channel. Studio starts from those stacks and does
//! the color processing itself. This module lists a target's channel stacks
//! on a server, downloads them, and registers them onto one grid with
//! Seiza, which is the first thing every later step needs.

use crate::color::StackColorSource;
use anyhow::{anyhow, bail, Context, Result};
use psf_guard_workers::workers::Workers;
use serde::de::DeserializeOwned;
use std::path::Path;

// Registering channel stacks and running a document's Linear steps on them
// is shared with PSF Studio.
pub use psf_studio_core::channels::{
    average, line_channel, seam_spacing, shift_mirrored, shifted_passes, unshift, ChainResult,
    ChainRun, ChannelContinuum, ChannelPlacement, ChannelRegistration, ChannelState, LinearProgram,
    LinearStep, LinearTools, Pass, RegisteredChannels, SHIFTED_PASS,
};

/// Whether `job_id` is a stack job id as PSF Guard makes them: 64
/// hexadecimal digits, the rule the server's stack routes check.
pub fn is_job_id(job_id: &str) -> bool {
    job_id.len() == 64 && job_id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A frame's plate solve as a sources folder keeps it: the solution, with
/// the camera its FITS file names (`INSTRUME`), which
/// `psf_studio_core::calibration::KeptSolve` reads to find the sensor.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FrameSolve {
    #[serde(flatten)]
    pub solution: psf_guard_quality::astrometry::AstrometrySolutionResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
}

/// One database on a PSF Guard server.
pub struct Server {
    client: reqwest::Client,
    /// `http://host:port/api/db/<database>`.
    database_url: String,
    token: Option<String>,
}

impl Server {
    pub fn new(origin: &str, database: &str, token: Option<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            database_url: format!("{}/api/db/{database}", origin.trim_end_matches('/')),
            token,
        }
    }

    fn get(&self, url: String) -> reqwest::RequestBuilder {
        let request = self.client.get(url);
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    /// The plate solve of one frame: the one the server has, or a new one
    /// when it has none, with the camera the frame's file names. `None`
    /// when the frame cannot be solved; the reason is the server's.
    pub async fn frame_solve(
        &self,
        image_id: psf_stacking::ids::ImageId,
    ) -> Result<Option<FrameSolve>> {
        let url = format!("{}/images/{image_id}/astrometry", self.database_url);
        let known: serde_json::Value = self.data(url.clone()).await?;
        // Only a solve of the pixels shows where the stars are; a WCS from
        // the file's header may describe other pixels.
        let pixel_solve = !known["solution"].is_null() && known["mode"] != "embedded_wcs";
        let analysis = if !pixel_solve {
            let request = self.client.post(url);
            let request = match &self.token {
                Some(token) => request.bearer_auth(token),
                None => request,
            };
            let response = request.send().await?;
            let status = response.status();
            let body: serde_json::Value = response
                .json()
                .await
                .with_context(|| format!("reading the server's reply ({status})"))?;
            if !status.is_success() {
                let reason = body["error"].as_str().unwrap_or("no reason given");
                bail!("the server could not solve the frame ({status}): {reason}");
            }
            body["data"].clone()
        } else {
            known
        };
        if analysis["solution"].is_null() {
            return Ok(None);
        }
        let solution = serde_json::from_value(analysis["solution"].clone())
            .context("reading the frame's plate solve")?;
        // Color calibration finds an automatic sensor from the camera, as
        // PSF Studio's kept solve has it.
        let camera = analysis["camera"]
            .as_str()
            .filter(|camera| !camera.is_empty())
            .map(str::to_string);
        Ok(Some(FrameSolve { solution, camera }))
    }

    /// Reads the `data` of the server's reply to a GET.
    async fn data<T: DeserializeOwned>(&self, url: String) -> Result<T> {
        let response = self.get(url).send().await?;
        let status = response.status();
        let body: serde_json::Value = response
            .json()
            .await
            .with_context(|| format!("reading the server's reply ({status})"))?;
        if !status.is_success() {
            let reason = body["error"].as_str().unwrap_or("no reason given");
            bail!("the server refused the request ({status}): {reason}");
        }
        serde_json::from_value(body["data"].clone()).context("reading the server's reply")
    }

    /// A target's name and its current channel stacks: every stack of
    /// every channel. The first stack of each channel comes first, in the
    /// server's order of the channels, and the further stacks of a channel
    /// after them, as PSF Studio orders them for a new picture. Of several
    /// stacks of a channel, the one with the most integrated exposure is
    /// first, then the one with the most frames, then the first listed.
    pub async fn channel_stacks(
        &self,
        project_id: psf_stacking::ids::ProjectId,
        target_id: psf_stacking::ids::TargetId,
    ) -> Result<(String, Vec<StackColorSource>)> {
        let catalog: serde_json::Value = self
            .data(format!(
                "{}/projects/{project_id}/stack-previews/color",
                self.database_url
            ))
            .await?;
        let target = catalog["targets"]
            .as_array()
            .and_then(|targets| {
                targets
                    .iter()
                    .find(|target| target["target_id"] == target_id.get())
            })
            .ok_or_else(|| {
                anyhow!("project {project_id} has no channel stacks for target {target_id}")
            })?;
        let stacks: Vec<StackColorSource> =
            serde_json::from_value(target["source_candidates"].clone())
                .context("reading the target's channel stacks")?;
        // A downloaded stack's file is named after its job, so an id the
        // server's stack routes would refuse is refused here before it is
        // part of a path or a URL.
        if let Some(stack) = stacks.iter().find(|stack| !is_job_id(&stack.job_id)) {
            bail!(
                "the server listed the {} stack with the job id {:?}, which is not 64 \
                 hexadecimal digits",
                stack.filter_name,
                stack.job_id
            );
        }
        // A channel with a stack PSF Guard made and a stack WBPP made
        // opens from PSF Guard's, as PSF Studio does by default.
        let own_roles: Vec<_> = stacks
            .iter()
            .filter(|stack| !stack.wbpp)
            .map(|stack| stack.role)
            .collect();
        let stacks = stacks
            .into_iter()
            .filter(|stack| !stack.wbpp || !own_roles.contains(&stack.role));
        let preference = |stack: &StackColorSource| {
            let exposure = stack
                .total_exposure_seconds
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                .map_or(0, |seconds| (seconds * 1000.0) as u64);
            std::cmp::Reverse((exposure, stack.accepted_frames))
        };
        let mut by_role: Vec<Vec<StackColorSource>> = Vec::new();
        for stack in stacks {
            match by_role
                .iter_mut()
                .find(|of_role| of_role[0].role == stack.role)
            {
                Some(of_role) => of_role.push(stack),
                None => by_role.push(vec![stack]),
            }
        }
        for of_role in &mut by_role {
            of_role.sort_by_key(preference);
        }
        let most = by_role.iter().map(Vec::len).max().unwrap_or(0);
        let mut ordered: Vec<StackColorSource> = Vec::new();
        for number in 0..most {
            for of_role in &by_role {
                if let Some(stack) = of_role.get(number) {
                    ordered.push(stack.clone());
                }
            }
        }
        let name = target["target_name"]
            .as_str()
            .map_or_else(|| format!("Target {target_id}"), str::to_string);
        Ok((name, ordered))
    }

    /// Downloads a channel stack's FITS to `path`, a piece at a time.
    pub async fn download_stack(&self, stack: &StackColorSource, path: &Path) -> Result<u64> {
        self.download(stack, "fits", path)
            .await?
            .ok_or_else(|| anyhow!("the server has no {} stack", stack.filter_name))
    }

    /// Downloads the map of where a stack's frames clipped, which the
    /// stacker recorded. `None` when the stack has none.
    pub async fn download_clipped(
        &self,
        stack: &StackColorSource,
        path: &Path,
    ) -> Result<Option<u64>> {
        self.download(stack, "clipped", path).await
    }

    /// Downloads one file of a stack to `path` through a partial file.
    /// `None` when the server has no such file.
    async fn download(
        &self,
        stack: &StackColorSource,
        file: &str,
        path: &Path,
    ) -> Result<Option<u64>> {
        use std::io::Write;
        let url = format!(
            "{}/stack-previews/{}/{}/{file}?v={}",
            self.database_url, stack.job_id, stack.group_index, stack.artifact_revision
        );
        let response = self.get(url).send().await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND && file != "fits" {
            let _ = std::fs::remove_file(path);
            return Ok(None);
        }
        let mut response = response
            .error_for_status()
            .with_context(|| format!("downloading the {} stack", stack.filter_name))?;
        let partial = path.with_extension("fits.part");
        let mut output = std::fs::File::create(&partial)
            .with_context(|| format!("creating {}", partial.display()))?;
        let mut bytes = 0;
        while let Some(chunk) = response.chunk().await? {
            output.write_all(&chunk)?;
            bytes += chunk.len() as u64;
        }
        output.sync_all()?;
        std::fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))?;
        Ok(Some(bytes))
    }
}

/// Runs a document's tools on PSF Guard's workers, this machine's and any
/// connected to it, and keeps each result under its `cache`.
pub type WorkerTools<'a> = psf_studio_core::tools::host::HostTools<'a, Workers>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_job_id_of_64_hex_digits_is_taken_from_a_server() {
        assert!(is_job_id(&"a1".repeat(32)));
        assert!(is_job_id(&"AB".repeat(32)));
        assert!(!is_job_id(""));
        assert!(!is_job_id(&"a".repeat(63)));
        assert!(!is_job_id(&"g".repeat(64)));
        assert!(!is_job_id(&format!("../{}", "a".repeat(61))));
        assert!(!is_job_id(&format!("{}/..", "a".repeat(61))));
        // 64 bytes, but not 64 digits.
        assert!(!is_job_id(&format!("{}é", "a".repeat(62))));
    }
}
