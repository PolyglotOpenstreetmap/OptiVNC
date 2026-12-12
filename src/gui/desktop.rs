use super::{InitialSettings, OptiVncApp, sftp_ui};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Workspace {
    Vnc,
    Sftp,
}

pub(super) struct DesktopApp {
    vnc: OptiVncApp,
    sftp: sftp_ui::Workspace,
    workspace: Workspace,
}

impl DesktopApp {
    pub(super) fn new(cc: &eframe::CreationContext<'_>, initial: Option<InitialSettings>) -> Self {
        Self {
            sftp: sftp_ui::Workspace::new(cc.storage),
            vnc: OptiVncApp::new(cc, initial),
            workspace: Workspace::Vnc,
        }
    }
}

impl eframe::App for DesktopApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("desktop_workspace").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.workspace, Workspace::Vnc, "VNC");
                ui.selectable_value(&mut self.workspace, Workspace::Sftp, "SFTP");
            });
        });

        let ctx = ui.ctx().clone();
        self.sftp.poll(&ctx);
        egui::CentralPanel::default().show(ui, |ui| match self.workspace {
            Workspace::Vnc => self.vnc.ui(ui),
            Workspace::Sftp => {
                self.vnc.poll_session_events(&ctx);
                self.vnc.show_detached_sessions(&ctx);
                self.sftp.ui(ui);
            }
        });
        self.sftp.show_detached(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::App::save(&mut self.vnc, storage);
        self.sftp.save(storage);
    }
}
