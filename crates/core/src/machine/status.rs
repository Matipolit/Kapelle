//! What a machine says of itself, and what Test says of its invisible screen.

use minicbor::{Decode, Encode};

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct MachineStatus {
    #[n(0)]
    pub kapelle: String,
    #[n(1)]
    pub os: String,
    #[n(2)]
    pub cpus: u32,
    /// Whether the service keeps running after its ssh session ends.
    #[n(3)]
    pub lingering: bool,
    /// The GPUs' names; empty if none was found.
    #[n(4)]
    #[cbor(default)]
    pub gpus: Vec<String>,
    /// Whether waypipe is installed there; `None` from a Kapelle that doesn't say.
    #[n(5)]
    pub waypipe: Option<bool>,
    /// Whether an invisible screen can be had there (`kwin_wayland` and `dbus-run-session`
    /// installed); `None` from a Kapelle that doesn't say.
    #[n(6)]
    pub screen: Option<bool>,
    /// What is missing there for the invisible screen and its screenshots: `kwin_wayland`,
    /// `dbus-run-session`, `XDG_RUNTIME_DIR`, `Xwayland` (X11 apps), `spectacle` (screenshots).
    #[n(7)]
    #[cbor(default)]
    pub screen_missing: Vec<String>,
}
