use std::path::PathBuf;

use ely_gpui_component::{
    forms::TextInput,
    i18n::text,
    menus::{Menu, MenuItem},
    overlays::{AlertDialog, PromptDialog},
    primitives::Severity,
};
use gpui::{AppContext, ClipboardItem, Context, Entity, Subscription, Window};

use super::{Files, Here, here_folder, ops};
use crate::sessions;

pub(super) struct Creation {
    parent: PathBuf,
    folder: bool,
    input: Entity<TextInput>,
    _changes: Subscription,
}

impl Files {
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        log::info!("files: refreshing {}", self.root.display());
        self.show(&self.root.clone(), self.remote.clone(), cx);
    }

    pub(super) fn menu(&self, path: PathBuf, folder: bool, cx: &Context<Self>) -> Menu {
        let refresh = cx.entity();
        if self.remote.is_some() {
            let copy = path;
            return Menu::new()
                .item(
                    MenuItem::new(text(cx, "et.files.refresh", &[])).on_click(move |_, cx| {
                        refresh.update(cx, |files, cx| files.refresh(cx));
                    }),
                )
                .separator()
                .item(MenuItem::new(text(cx, "et.files.copy_path", &[])).on_click(
                    move |_, cx| match copy.to_str() {
                        Some(text) => {
                            log::info!("files: copied {text}");
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        }
                        None => log::error!("files: {} is no UTF-8 to copy", copy.display()),
                    },
                ));
        }
        let (open, host, here) = (path.clone(), cx.entity(), here_folder(&path, folder));
        let mut menu = Menu::new()
            .item(
                MenuItem::new(text(cx, "et.files.open", &[])).on_click(move |_, cx| {
                    log::info!("files: opening {}", open.display());
                    cx.open_with_system(&open);
                }),
            )
            .item(
                MenuItem::new(text(cx, "et.files.new_session", &[]))
                    .on_click(move |_, cx| host.update(cx, |_, cx| cx.emit(Here(here.clone())))),
            )
            .separator()
            .item(
                MenuItem::new(text(cx, "et.files.refresh", &[])).on_click(move |_, cx| {
                    refresh.update(cx, |files, cx| files.refresh(cx));
                }),
            );
        let parent = if folder {
            Some(path.clone())
        } else {
            path.parent().map(|p| p.to_path_buf())
        };
        for (label, folder) in [("et.files.new_file", false), ("et.files.new_folder", true)] {
            let (files, parent) = (cx.entity(), parent.clone());
            menu = menu.item(
                MenuItem::new(text(cx, label, &[]))
                    .disabled(self.busy || parent.is_none())
                    .on_click(move |window, cx| {
                        if let Some(parent) = &parent {
                            files.update(cx, |files, cx| {
                                files.begin_create(parent.clone(), folder, window, cx)
                            });
                        }
                    }),
            );
        }
        let (reveal, copy) = (path.clone(), path.clone());
        menu = menu
            .separator()
            .item(
                MenuItem::new(text(cx, super::REVEAL, &[])).on_click(move |_, cx| {
                    log::info!("files: revealing {}", reveal.display());
                    cx.reveal_path(&reveal);
                }),
            )
            .item(
                MenuItem::new(text(cx, "et.files.copy_path", &[])).on_click(
                    move |_, cx| match copy.to_str() {
                        Some(text) => {
                            log::info!("files: copied {text}");
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        }
                        None => log::error!("files: {} is no UTF-8 to copy", copy.display()),
                    },
                ),
            );
        let files = cx.entity();
        menu.separator().item(
            MenuItem::new(text(cx, "et.files.trash", &[]))
                .disabled(self.busy || path == self.root)
                .on_click(move |_, cx| {
                    files.update(cx, |files, cx| {
                        files.run(ops::Operation::Trash(path.clone()), cx)
                    });
                }),
        )
    }

    fn begin_create(
        &mut self,
        parent: PathBuf,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let input = cx.new(|cx| TextInput::new(window, cx));
        let changes = cx.observe(&input, |_, _, cx| cx.notify());
        self.creating = Some(Creation {
            parent,
            folder,
            input,
            _changes: changes,
        });
        cx.notify();
    }

    pub(super) fn creation_dialog(&self, cx: &Context<Self>) -> Option<PromptDialog> {
        let creating = self.creating.as_ref()?;
        let (close, submit) = (cx.entity(), cx.entity());
        let (parent, folder) = (creating.parent.clone(), creating.folder);
        // The check runs with no context, so its words are read now.
        let problems = ops::NAME_PROBLEMS.map(|key| (key, text(cx, key, &[])));
        let said = move |key: &str| {
            let found = problems.iter().find(|(each, _)| *each == key);
            found.expect("each name problem is listed").1.clone()
        };
        Some(
            PromptDialog::new(
                "files-create",
                text(
                    cx,
                    if folder {
                        "et.files.new_folder"
                    } else {
                        "et.files.new_file"
                    },
                    &[],
                ),
                &creating.input,
                move |_, cx| {
                    close.update(cx, |files, cx| {
                        files.creating = None;
                        cx.notify();
                    });
                },
            )
            .label(text(
                cx,
                "et.files.name_in",
                &[(
                    "folder",
                    &sessions::shown(&parent, dirs::home_dir().as_deref()),
                )],
            ))
            .submit(text(cx, "et.files.create", &[]))
            .check(move |name| match ops::name_problem(name) {
                Some(key) => Err(said(key)),
                None => Ok(()),
            })
            .on_submit(move |name, _, cx| {
                let operation = ops::Operation::Create {
                    parent: parent.clone(),
                    name: name.to_string(),
                    folder,
                };
                submit.update(cx, |files, cx| files.run(operation, cx));
            }),
        )
    }

    pub(super) fn error_dialog(&self, cx: &Context<Self>) -> Option<AlertDialog> {
        let error = self.error.clone()?;
        let close = cx.entity();
        Some(AlertDialog::new(
            "files-error",
            Severity::Danger,
            text(cx, "et.files.failed", &[]),
            error,
            move |_, cx| {
                close.update(cx, |files, cx| {
                    files.error = None;
                    cx.notify();
                });
            },
        ))
    }

    fn run(&mut self, operation: ops::Operation, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let path = operation.path();
        if matches!(operation, ops::Operation::Trash(_)) && path == self.root {
            return;
        }
        self.busy = true;
        self.error = None;
        let (root, generation) = (self.root.clone(), self.generation);
        log::info!("files: starting {operation:?}");
        let task = cx.background_spawn(async move {
            let result = operation.run();
            (operation, result)
        });
        cx.spawn(async move |files, cx| {
            let (operation, result) = task.await;
            if let Err(error) = &result {
                log::error!("files: {operation:?} failed: {error:#}");
            }
            files
                .update(cx, |files, cx| {
                    if files.root != root || files.generation != generation {
                        return;
                    }
                    files.busy = false;
                    match result {
                        Ok(()) => {
                            log::info!("files: completed {operation:?}");
                            match operation {
                                ops::Operation::Create { parent, .. } => {
                                    files.tree.open.insert(parent);
                                    files.tree.selected = Some(path);
                                }
                                ops::Operation::Trash(_) => {
                                    files.listings.retain(|p, _| !p.starts_with(&path));
                                    files.tree.open.retain(|p| !p.starts_with(&path));
                                    files.tree.selected = path.parent().map(|p| p.to_path_buf());
                                }
                            }
                            files.tree.menu = None;
                            files.refresh(cx);
                        }
                        Err(error) => {
                            files.error = Some(format!(
                                "{}: {error:#}",
                                sessions::one_line(&path.to_string_lossy())
                            ))
                        }
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }
}
