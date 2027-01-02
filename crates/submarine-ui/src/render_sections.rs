//! Setup-and-guidance render sections: output device routing, Windows
//! driver onboarding, and the per-app meeting instructions. Methods here
//! are `impl SubmarineApp` extensions split out of render_main.rs to keep
//! files under the size norm — behavior is unchanged.

use eframe::egui;

impl crate::SubmarineApp {
    /// Output device picker plus the Windows driver-onboarding block.
    /// Linux never shows any of this: routing there is always the automatic
    /// user-session virtual microphone.
    pub(crate) fn render_output_section(&mut self, ui: &mut egui::Ui) {
        // Linux routes through the automatic user-session virtual
        // microphone; explicit output selection only makes sense on
        // Windows/macOS, where cpal device names are not PulseAudio
        // sink names and the engine's named-route lookup applies.
        if cfg!(not(target_os = "linux")) {
            ui.add_space(4.0);
            ui.label("Output device");
            let output_selected = self
                .settings
                .output_device
                .clone()
                .unwrap_or_else(|| "virtual microphone (auto)".to_string());
            egui::ComboBox::from_id_salt("output_device")
                .selected_text(output_selected)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            self.settings.output_device.is_none(),
                            "virtual microphone (auto)",
                        )
                        .clicked()
                    {
                        self.settings.output_device = None;
                        self.engine_setting_changed();
                    }
                    for device in self.output_devices.clone() {
                        if ui
                            .selectable_label(
                                self.settings.output_device.as_deref() == Some(device.as_str()),
                                &device,
                            )
                            .clicked()
                        {
                            self.settings.output_device = Some(device);
                            self.engine_setting_changed();
                        }
                    }
                });
            ui.label(
                "Pick the virtual playback device (\"Submarine Virtual Output\", or \"CABLE Input\" before the rename)",
            );

            // Windows-only driver onboarding: no cable device means the
            // virtual microphone does not exist yet, so Zoom/Teams cannot
            // receive isolated audio at all. The one-click install is the
            // user-approved flow: the app downloads the vendor installer
            // and Windows shows a single UAC prompt.
            // Cable appeared but nothing is selected yet — default onto it
            // automatically. This is what closes the install→works loop the
            // user asked for: they click install, approve UAC, and the next
            // engine start routes isolated audio into the cable without them
            // understanding what a playback endpoint is. An explicit later
            // choice is never overridden (this only fires when unset).
            if cfg!(target_os = "windows")
                && self.settings.output_device.is_none()
                && let Some(cable) = self
                    .output_devices
                    .iter()
                    .find(|name| crate::driver_install::is_virtual_render(name))
                    .cloned()
            {
                self.settings.output_device = Some(cable);
                self.engine_setting_changed();
            }
            if cfg!(target_os = "windows")
                && !crate::driver_install::cable_present(&self.output_devices)
            {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "No virtual microphone found — Zoom/Teams cannot hear your isolated voice yet.",
                    )
                    .color(crate::theme::amber()),
                );
                let installing = self.driver_install_rx.is_some();
                let label = if installing {
                    "downloading installer…"
                } else {
                    "Install virtual microphone (one-time, admin)"
                };
                if ui
                    .add_enabled(
                        !installing,
                        egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                            .fill(crate::theme::blue()),
                    )
                    .clicked()
                {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.driver_install_rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::driver_install::download_and_launch_installer());
                    });
                }
                if !self.driver_install_msg.is_empty() {
                    ui.label(egui::RichText::new(&self.driver_install_msg).small());
                }
                // The no-admin fallback the whole extension path exists for:
                // locked-down corporate machines cannot install the driver,
                // but most of their meetings run in a browser anyway, where
                // the extension isolates the voice with zero admin and zero
                // driver. Offer it at exactly the moment the user discovers
                // they need it.
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "No admin on this machine? Meetings in Chrome or Edge still work:",
                    )
                    .small(),
                );
                ui.hyperlink_to(
                    "get the browser extension (zero admin)",
                    "https://github.com/badruprasanth8/submarine/releases/latest",
                );
            }

            // Cable installed but still carrying the vendor name: the user
            // hunting "Submarine" in their meeting app's microphone list
            // finds nothing. One more elevated click rewrites the endpoint
            // friendly names — the install payload's rebrand phase in
            // standalone mode.
            if cfg!(target_os = "windows")
                && crate::driver_install::cable_present(&self.output_devices)
                && crate::driver_install::cable_needs_rebrand(&self.input_device_names)
            {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "The virtual microphone still shows as \"CABLE Output\" in meeting apps.",
                    )
                    .small(),
                );
                let installing = self.driver_install_rx.is_some();
                if ui
                    .add_enabled(
                        !installing,
                        egui::Button::new("Rename it to Submarine Microphone (one-time, admin)"),
                    )
                    .clicked()
                {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.driver_install_rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::driver_install::launch_rebrand());
                    });
                }
                if !self.driver_install_msg.is_empty() {
                    ui.label(egui::RichText::new(&self.driver_install_msg).small());
                }
            }
        }
    }

    /// The "I installed it — now what?" answer: where to pick the virtual
    /// microphone inside each meeting app. Shown only while the routing
    /// half exists (Linux virtual mic ready, or Windows cable installed)
    /// because earlier than that the instructions are noise.
    pub(crate) fn render_meeting_guidance(&self, ui: &mut egui::Ui) {
        let mic_name = if cfg!(target_os = "linux") {
            // device.description of the remap-source — how PulseAudio and
            // PipeWire apps actually list it in their microphone pickers.
            Some("Submarine_Microphone")
        } else if cfg!(target_os = "windows")
            && crate::driver_install::cable_present(&self.output_devices)
        {
            Some("CABLE Output")
        } else {
            None
        };
        ui.label(crate::theme::heading("Use it in your meetings"));
        ui.add_space(4.0);
        let Some(mic_name) = mic_name else {
            // Windows before the driver install: the card would otherwise be
            // empty — point at the fix instead.
            ui.label(crate::theme::secondary(
                "no virtual microphone yet — install it from the Setup tab, then choose it in your meeting apps",
            ));
            return;
        };
        ui.label(
            egui::RichText::new(format!(
                "In each app, open its audio settings and choose \"{mic_name}\" as the microphone:"
            ))
            .small(),
        );
        for (app, path) in [
            ("Zoom", "Settings > Audio > Microphone"),
            ("Microsoft Teams", "Settings > Devices > Microphone"),
            ("Google Meet", "Settings > Audio > Microphone"),
            ("Discord", "Settings > Voice & Video > Input Device"),
        ] {
            ui.horizontal(|ui| {
                // Fixed-width name column: ragged left edges read as
                // unfinished, aligned columns read as a settings page.
                ui.allocate_ui(egui::vec2(105.0, 16.0), |ui| {
                    ui.label(egui::RichText::new(app).strong().small());
                });
                ui.label(
                    egui::RichText::new(path)
                        .small()
                        .color(crate::theme::text_secondary()),
                );
            });
        }
    }
}
