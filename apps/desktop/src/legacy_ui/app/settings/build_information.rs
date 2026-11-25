use crate::{build_info, localization::tr};
use eframe::egui;
use std::path::{Path, PathBuf};

pub(super) fn draw(interface: &mut egui::Ui, settings: &Path) -> anyhow::Result<Option<PathBuf>> {
    let information = build_info::information();
    interface.label(format!("Campfire {}", information.version));
    interface.label(tr!(
        commit,
        information.revision.as_deref().unwrap_or(tr!(unknown))
    ));
    match information.modified_checkout {
        Some(true) => {
            interface.label(tr!(tracked_git_files_were_modified_at_build_time));
        }
        None => {
            interface.label(tr!(the_state_of_tracked_git_files_is_unknown));
        }
        Some(false) => {}
    }
    interface.label(&information.compiler);
    interface.label(tr!(platform, information.target, information.profile));
    interface.collapsing(tr!(build_dependencies), |interface| {
        interface.label(tr!(cargo_lock_also_lists_build_and_test_tools_and));
        egui::ScrollArea::vertical()
            .max_height(220.0)
            .show(interface, |interface| {
                for package in &information.packages {
                    interface.label(format!("{} {}", package.name, package.version));
                }
            });
    });
    if interface.button(tr!(save_build_information)).clicked() {
        return build_info::save(settings).map(Some);
    }
    Ok(None)
}
