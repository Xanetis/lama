// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The playback devices of the system. The user picks one of them and it
//! stays picked (decision 44): Lama never moves to another one by itself.

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

/// A device as remembered in `stan.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceChoice {
    pub id: String,
    /// To say what is missing when it is not plugged in.
    pub name: String,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub choice: DeviceChoice,
    /// The one set as the default in Windows.
    pub default: bool,
}

fn default_id() -> Option<String> {
    let device = cpal::default_host().default_output_device()?;
    Some(device.id().ok()?.to_string())
}

/// All devices that can play now. Asks Windows, so not from the UI thread.
pub fn list() -> Vec<OutputDevice> {
    let default = default_id();
    let Ok(devices) = cpal::default_host().devices() else {
        return Vec::new();
    };
    let mut list: Vec<OutputDevice> = devices
        .filter_map(|d| {
            let about = d.description().ok()?;
            let id = d.id().ok()?.to_string();
            // Not `supports_output`: that tries every format on every device.
            about.supports_output().then(|| OutputDevice {
                default: default.as_ref() == Some(&id),
                choice: DeviceChoice {
                    id,
                    name: about.name().to_owned(),
                },
            })
        })
        .collect();
    // The usual choice on top, the rest as Windows has them.
    list.sort_by_key(|d| !d.default);
    list
}

/// The device with this id, or the present Windows default. Always a
/// particular device: a stream on "whatever is the default" breaks as soon
/// as the default changes.
pub(super) fn find(id: Option<&str>) -> Option<cpal::Device> {
    let id = match id {
        Some(id) => id.to_owned(),
        None => default_id()?,
    };
    cpal::default_host().device_by_id(&id.parse().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also passes on a computer without any sound.
    #[test]
    fn devices_have_names_and_one_default_and_can_be_found() {
        let start = std::time::Instant::now();
        let all = list();
        println!("{:?}: {all:#?}", start.elapsed());
        assert!(all.iter().filter(|d| d.default).count() <= 1);
        for d in &all {
            assert!(!d.choice.name.is_empty());
            assert!(find(Some(&d.choice.id)).is_some());
        }
        assert_eq!(find(None).is_some(), all.iter().any(|d| d.default));
        assert!(find(Some("wasapi:nie ma takiego")).is_none());
    }
}
