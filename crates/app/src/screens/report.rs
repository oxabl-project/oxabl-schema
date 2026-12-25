//! The schema report: asks where to write it, then writes it as one web page.

use std::path::Path;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{Context, Entity, Window};
use oxabl_schema_api::{Command, VersionRef};

use crate::session::Session;

/// Asks for a file and writes a report of the working copy there. A failure
/// shows as the session shows every failure.
pub fn export<T: 'static>(
    session: &Entity<Session>,
    findings: bool,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let Some(project) = session.read(cx).project.clone() else {
        return;
    };
    let folder = Path::new(&project.path)
        .parent()
        .map(Path::to_path_buf)
        .filter(|folder| !folder.as_os_str().is_empty())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let name = format!("{}-report.html", project.name);
    let path = cx.prompt_for_new_path(&folder, Some(&name));
    let session = session.clone();
    cx.spawn_in(window, async move |_, cx| {
        let Ok(Ok(Some(path))) = path.await else {
            return;
        };
        let path = path.to_string_lossy().into_owned();
        let command = Command::ExportReport {
            version: VersionRef::Draft,
            path: path.clone(),
            findings,
        };
        cx.update(|window, cx| {
            let handle = window.window_handle();
            session.update(cx, |session, cx| {
                session.send(command, cx, move |session, _, cx| {
                    let text = format!("Saved {path}.");
                    session.announce(text.clone(), cx);
                    handle
                        .update(cx, |_, window, cx| {
                            window.push_notification(Notification::success(text), cx);
                        })
                        .ok();
                });
            });
        })
        .ok();
    })
    .detach();
}
