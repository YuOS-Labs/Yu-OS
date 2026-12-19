//! Location. The client sends where it is, and the daemon gives it to GeoClue
//! as its static source (`/etc/geolocation`), so what asks GeoClue on the
//! desktop (time zone, weather, the agent) gets the client's location rather
//! than the machine's. The file goes when the client stops sending; an
//! administrator's own static location is left alone.

use std::io::Write;

use ironrdp_dvc::DrdynvcServer;
use ironrdp_rdpel::server::{LocationFix, LocationHandler, LocationServer};
use ironrdp_server::DynamicChannelFactory;

const FILE: &str = "/etc/geolocation";
const MARK: &str = "# The location of the Yu OS remote desktop client";
/// Accuracy in meters when the client does not say.
const ACCURACY: f64 = 100.0;

pub struct Factory;

impl DynamicChannelFactory for Factory {
    fn attach(&self, channels: DrdynvcServer) -> DrdynvcServer {
        channels.with_dynamic_channel(LocationServer::new(Box::new(Geolocation)))
    }
}

struct Geolocation;

impl LocationHandler for Geolocation {
    fn on_location(&mut self, fix: LocationFix) {
        if ours() {
            let accuracy = fix.horizontal_accuracy.unwrap_or(ACCURACY);
            let text = format!("{MARK}\n{}\n{}\n{}\n{accuracy}\n", fix.latitude, fix.longitude, fix.altitude);
            if let Err(error) = replace(&text) {
                tracing::warn!(%error, "could not pass on the client's location");
            }
        }
    }

    fn on_closed(&mut self) {
        if ours() {
            let _ = std::fs::remove_file(FILE);
        }
    }
}

/// Whether the file is missing or was written here.
fn ours() -> bool {
    match std::fs::read_to_string(FILE) {
        Ok(text) => text.starts_with(MARK),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// GeoClue watches the file, so it is replaced whole.
fn replace(text: &str) -> std::io::Result<()> {
    let temporary = format!("{FILE}.yuos-remote");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, FILE)
}
