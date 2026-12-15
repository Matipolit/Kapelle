//! What the machine says of itself: its system, its GPUs, what it can run.

use super::*;

pub(super) fn machine_status(kapelle: &str, gpus: &[String], waypipe: bool, screen: &Support) -> MachineStatus {
    let os = std::fs::read_to_string("/etc/os-release").ok().and_then(|text| pretty_name(&text)).unwrap_or_else(|| "Linux".to_owned());
    let cpus = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    let lingering = std::env::var_os("USER").is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists());
    MachineStatus { kapelle: kapelle.to_owned(), os, cpus, lingering, gpus: gpus.to_vec(), waypipe: Some(waypipe), screen: Some(screen.usable()), screen_missing: screen.missing() }
}

/// Runs `find` on a thread of its own; what it finds goes into the cell returned, empty if it can't run.
pub(super) fn find_gpus(find: Arc<dyn Fn() -> Vec<String> + Send + Sync>) -> Arc<OnceLock<Vec<String>>> {
    let gpus = Arc::new(OnceLock::new());
    let found = gpus.clone();
    let spawned = std::thread::Builder::new().name("gpu-names".into()).spawn(move || {
        let names = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| find())).unwrap_or_default();
        let _ = found.set(names);
    });
    if let Err(err) = spawned {
        log::warn!("remote: couldn't start looking for GPUs: {err}");
        let _ = gpus.set(Vec::new());
    }
    gpus
}

/// The GPUs' names, from `nvidia-smi` or else `lspci`; none if neither finds any.
pub(super) fn find_gpu_names() -> Vec<String> {
    run_for_five_seconds("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"])
        .map(|text| nvidia_names(&text))
        .filter(|names| !names.is_empty())
        .or_else(|| run_for_five_seconds("lspci", &["-mm"]).map(|text| lspci_gpus(&text)))
        .unwrap_or_default()
}

/// A program's output if it succeeds within 5 s; past that it is killed.
pub(super) fn run_for_five_seconds(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let mut bytes = Vec::new();
        if stdout.read_to_end(&mut bytes).is_ok() {
            text = String::from_utf8_lossy(&bytes).into_owned();
        }
        let _ = sender.send(text);
    });
    match receiver.recv_timeout(Duration::from_secs(5)) {
        Ok(text) => child.wait().ok()?.success().then_some(text),
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// The lines of `nvidia-smi --query-gpu=name --format=csv,noheader`.
pub(super) fn nvidia_names(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

/// The device names of the display controllers in `lspci -mm`: each line is
/// `slot "class" "vendor" "device" ...`, with quoted fields.
pub(super) fn lspci_gpus(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('"').skip(1).step_by(2);
            let class = fields.next()?;
            let _vendor = fields.next()?;
            let device = fields.next()?;
            (class.starts_with("VGA") || class.starts_with("3D") || class.starts_with("Display")).then(|| device.to_owned())
        })
        .collect()
}

/// `PRETTY_NAME` from an os-release file.
pub(super) fn pretty_name(os_release: &str) -> Option<String> {
    let value = os_release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="))?.trim();
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_os_is_its_pretty_name() {
        assert_eq!(pretty_name("NAME=\"Fedora Linux\"\nPRETTY_NAME=\"Fedora Linux 43 (KDE Plasma)\"\n"), Some("Fedora Linux 43 (KDE Plasma)".into()));
        assert_eq!(pretty_name("PRETTY_NAME=Arch Linux\n"), Some("Arch Linux".into()));
        assert_eq!(pretty_name("NAME=x\n"), None);
    }

    #[test]
    fn gpus_are_read_from_either_tool() {
        assert_eq!(nvidia_names("NVIDIA GeForce RTX 4090\nNVIDIA GeForce RTX 3080\n\n"), ["NVIDIA GeForce RTX 4090", "NVIDIA GeForce RTX 3080"]);
        let lspci = "00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"UHD Graphics 630\" -r02 \"Dell\" \"0a\"\n01:00.0 \"3D controller\" \"NVIDIA Corporation\" \"GA102 [RTX 3090]\" -ra1 \"x\" \"y\"\n00:1f.3 \"Audio device\" \"Intel\" \"Smart Sound\" \"a\" \"b\"\n";
        assert_eq!(lspci_gpus(lspci), ["UHD Graphics 630", "GA102 [RTX 3090]"]);
    }
}
