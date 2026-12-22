//! Lunartail: a small GTK4/libadwaita front end for Mocktail.
//!
//! Pages: Play, Plugins, Settings, Advanced.
//! - Settings is generated from the keys that already exist in YOUR config.yaml
//!   (switches, dropdowns, number fields, text fields) and never adds new keys.
//! - Plugins discover Cordial-compatible plugins, manage profile capability
//!   grants, and run entry modules under Deno.
//! - Advanced has the FFlag list editor and raw editors for both files.

mod model;
mod plugins;

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::thread;

use adw::prelude::*;
use gtk::{gio, glib};
use serde_yaml::Value as Yaml;

use model::*;
use plugins::*;

const APP_ID: &str = "io.github.mrcl.Lunartail";

// ---------------------------------------------------------------- launching

enum Msg {
    Status(String),
    Done,
}

fn launch(cfg: LauncherCfg, plugin_list: Vec<Plugin>, tx: async_channel::Sender<Msg>) {
    let say = |s: String| {
        let _ = tx.send_blocking(Msg::Status(s));
    };
    run_hooks("pre_launch", &cfg, &plugin_list, &say);

    let mut parts: Vec<String> = cfg.wrapper.split_whitespace().map(String::from).collect();
    parts.extend(cfg.command.split_whitespace().map(String::from));
    if parts.is_empty() {
        say("No launch command set (see Settings).".into());
        let _ = tx.send_blocking(Msg::Done);
        return;
    }

    let mut cmd = Command::new(&parts[0]);
    cmd.args(&parts[1..]);
    for line in cfg.env.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                cmd.env(k, v.trim());
            }
        }
    }

    match cmd.spawn() {
        Ok(mut child) => {
            say("Mocktail is running.".into());
            let _ = child.wait();
        }
        Err(e) => say(format!("Could not start “{}”: {e}", parts[0])),
    }

    run_hooks("post_exit", &cfg, &plugin_list, &say);
    let _ = tx.send_blocking(Msg::Done);
}

// ---------------------------------------------------------------- small UI helpers

fn toast(overlay: &adw::ToastOverlay, msg: &str) {
    overlay.add_toast(adw::Toast::new(msg));
}

fn toast_short(overlay: &adw::ToastOverlay, msg: &str) {
    overlay.add_toast(adw::Toast::builder().title(msg).timeout(1).build());
}

fn buffer_text(buffer: &gtk::TextBuffer) -> String {
    buffer
    .text(&buffer.start_iter(), &buffer.end_iter(), false)
    .to_string()
}

fn text_card(buffer: &gtk::TextBuffer, height: i32) -> gtk::ScrolledWindow {
    let view = gtk::TextView::builder()
    .buffer(buffer)
    .monospace(true)
    .left_margin(10)
    .right_margin(10)
    .top_margin(8)
    .bottom_margin(8)
    .build();
    let scroll = gtk::ScrolledWindow::builder()
    .min_content_height(height)
    .child(&view)
    .build();
    scroll.add_css_class("card");
    scroll
}

fn button_row(buttons: &[&gtk::Button]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::End);
    row.set_margin_top(6);
    for b in buttons {
        row.append(*b);
    }
    row
}

fn esc(s: &str) -> String {
    glib::markup_escape_text(s).to_string()
}

fn scrolled_clamped(content: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let clamp = adw::Clamp::builder()
    .maximum_size(680)
    .child(content)
    .build();
    gtk::ScrolledWindow::builder()
    .child(&clamp)
    .hscrollbar_policy(gtk::PolicyType::Never)
    .build()
    .upcast()
}

fn padded_box() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 14);
    b.set_margin_top(18);
    b.set_margin_bottom(18);
    b.set_margin_start(12);
    b.set_margin_end(12);
    b
}

// ---------------------------------------------------------------- Play

fn play_page(cfg: Rc<RefCell<LauncherCfg>>) -> gtk::Widget {
    let play = gtk::Button::with_label("Play");
    play.add_css_class("suggested-action");
    play.add_css_class("pill");
    play.set_halign(gtk::Align::Center);

    let page = adw::StatusPage::builder()
    .icon_name("media-playback-start-symbolic")
    .title("Lunartail")
    .description("Ready.")
    .child(&play)
    .build();

    let (tx, rx) = async_channel::unbounded::<Msg>();
    {
        let (page, play) = (page.clone(), play.clone());
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    Msg::Status(s) => page.set_description(Some(&s)),
                                 Msg::Done => {
                                     play.set_sensitive(true);
                                     page.set_description(Some("Ready."));
                                 }
                }
            }
        });
    }

    play.connect_clicked(move |b| {
        b.set_sensitive(false);
        let snapshot = cfg.borrow().clone();
        let list = load_plugins();
        let tx = tx.clone();
        thread::spawn(move || launch(snapshot, list, tx));
    });

    page.upcast()
}

// ---------------------------------------------------------------- Plugins

fn primary_plugins_dir() -> PathBuf {
    plugins_dirs()
    .into_iter()
    .next()
    .map(|(dir, _)| dir)
    .unwrap_or_else(|| model::home().join(".local/share/cordial/plugins"))
}

fn plugins_page(cfg: Rc<RefCell<LauncherCfg>>, overlay: &adw::ToastOverlay) -> gtk::Widget {
    let banner = adw::Banner::new(
        "deno was not found on PATH or in Cordial's data folder, so scripted plugins cannot run. \
Arch: sudo pacman -S deno",
    );

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);

    let rebuild: Rc<dyn Fn()> = Rc::new({
        let (list, cfg, banner, overlay) =
        (list.clone(), cfg.clone(), banner.clone(), overlay.clone());
        move || {
            let found = load_plugins();
            let needs_deno = found.iter().any(|p| p.manifest.entry.is_some());
            banner.set_revealed(needs_deno && deno_path().is_none());

            while let Some(child) = list.first_child() {
                list.remove(&child);
            }

            if found.is_empty() {
                let dirs_text = plugins_dirs()
                .into_iter()
                .map(|(d, is_fp)| {
                    if is_fp {
                        format!("{} (Flatpak)", d.display())
                    } else {
                        d.display().to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
                let row = adw::ActionRow::builder()
                .title("No Cordial plugins found")
                .subtitle(esc(&format!("Put plugin folders in {dirs_text}")))
                .build();
                list.append(&row);
                return;
            }

            let mut profile_grants = load_grants("default");
            for p in found {
                let entry_desc = match (&p.manifest.entry, p.from_flatpak) {
                    (Some(entry), true) => format!("entry: {entry} · Flatpak"),
                                        (Some(entry), false) => format!("entry: {entry}"),
                                        (None, true) => "data-only plugin · Flatpak".to_string(),
                                        (None, false) => "data-only plugin".to_string(),
                };
                let subtitle = if p.manifest.description.is_empty() {
                    entry_desc
                } else {
                    format!("{}\n{entry_desc}", p.manifest.description)
                };
                let enabled = cfg.borrow().enabled_plugins.contains(&p.manifest.id);
                let expander = adw::ExpanderRow::builder()
                .title(esc(&p.manifest.name))
                .subtitle(esc(&subtitle))
                .show_enable_switch(true)
                .enable_expansion(enabled)
                .build();

                {
                    let (cfg, id) = (cfg.clone(), p.manifest.id.clone());
                    expander.connect_enable_expansion_notify(move |r| {
                        {
                            let mut c = cfg.borrow_mut();
                            c.enabled_plugins.retain(|x| x != &id);
                            if r.enables_expansion() {
                                c.enabled_plugins.push(id.clone());
                            }
                        }
                        let _ = cfg.borrow().save();
                    });
                }

                if p.manifest.capabilities.is_empty() {
                    let row = adw::ActionRow::builder()
                    .title("Declares no capabilities")
                    .subtitle("No profile capability grants required.")
                    .build();
                    expander.add_row(&row);
                } else {
                    for cap in &p.manifest.capabilities {
                        let granted_file = profile_grants
                        .get(&p.manifest.id)
                        .map_or(false, |g| g.iter().any(|x| x == cap));
                        let granted_cfg = cfg
                        .borrow()
                        .grants
                        .get(&p.manifest.id)
                        .map_or(false, |g| g.iter().any(|x| x == cap));
                        let row = adw::SwitchRow::builder()
                        .title(esc(cap))
                        .subtitle("Granted in Cordial profile “default”")
                        .active(granted_file || granted_cfg)
                        .build();

                        let (cfg, overlay, id, cap_name) = (
                            cfg.clone(),
                                                            overlay.clone(),
                                                            p.manifest.id.clone(),
                                                            cap.clone(),
                        );
                        row.connect_active_notify(move |r| {
                            let active = r.is_active();
                            {
                                let mut c = cfg.borrow_mut();
                                let entry = c.grants.entry(id.clone()).or_default();
                                entry.retain(|x| x != &cap_name);
                                if active {
                                    entry.push(cap_name.clone());
                                }
                            }
                            let _ = cfg.borrow().save();

                            let mut grants = load_grants("default");
                            let entry = grants.entry(id.clone()).or_default();
                            entry.retain(|x| x != &cap_name);
                            if active {
                                entry.push(cap_name.clone());
                            }
                            if let Err(e) = save_grants("default", &grants) {
                                toast(&overlay, &format!("Could not save Cordial grant: {e}"));
                            }
                        });
                        expander.add_row(&row);
                    }
                }

                // Keep local map in sync if a plugin had no capabilities.
                let _ = &mut profile_grants;
                list.append(&expander);
            }
        }
    });
    rebuild();

    let refresh = gtk::Button::with_label("Refresh");
    let open = gtk::Button::with_label("Open Cordial folder");

    {
        let rebuild = rebuild.clone();
        refresh.connect_clicked(move |_| rebuild());
    }
    {
        let overlay = overlay.clone();
        open.connect_clicked(move |_| {
            let dir = primary_plugins_dir();
            let _ = fs::create_dir_all(&dir);
            let uri = format!("file://{}", dir.display());
            if let Err(e) =
                gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>)
                {
                    toast(&overlay, &format!("Could not open folder: {e}"));
                }
        });
    }

    let note = gtk::Label::new(Some(
        "Discovers Cordial plugins from ~/.local/share/cordial/plugins/ \
(and Flatpak if present), saves grants to profiles/default/plugin-grants.json, \
and runs entry modules with Deno.",
    ));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("dim-label");

    let content = padded_box();
    content.append(&banner);
    content.append(&note);
    content.append(&list);
    content.append(&button_row(&[&refresh, &open]));
    scrolled_clamped(&content)
}

// ---------------------------------------------------------------- Settings (generated)

struct Item {
    widget: gtk::Widget,
    haystack: String,
    group: usize,
}

type YamlState = Rc<RefCell<Yaml>>;

fn config_path() -> PathBuf {
    mocktail_config_dir().join("config.yaml")
}

/// Applies one change to the in-memory tree and saves it. Reverts on failure.
fn commit(state: &YamlState, keys: &[String], new: Yaml, overlay: &adw::ToastOverlay) {
    let mut v = state.borrow_mut();
    let before = v.clone();
    if !set_path(&mut v, keys, new) {
        toast(overlay, "That setting no longer exists in config.yaml");
        return;
    }
    let saved = serde_yaml::to_string(&*v)
    .map_err(|e| e.to_string())
    .and_then(|text| write_with_backup(&config_path(), &text));
    match saved {
        Ok(()) => toast_short(overlay, "Saved"),
        Err(e) => {
            *v = before;
            toast(overlay, &format!("Not saved: {e}"));
        }
    }
}

fn make_row(leaf: &Leaf, state: &YamlState, overlay: &adw::ToastOverlay) -> (gtk::Widget, String) {
    let key = leaf.path.join(".");
    let meta = meta_for(&key);
    let title = if leaf.path.len() <= 2 {
        pretty(leaf.path.last().map(String::as_str).unwrap_or(&key))
    } else {
        leaf.path[1..]
        .iter()
        .map(|s| pretty(s))
        .collect::<Vec<_>>()
        .join(" › ")
    };
    let desc = meta.map(|m| m.desc).unwrap_or("");
    let subtitle = if desc.is_empty() {
        format!("<tt>{}</tt>", esc(&key))
    } else {
        format!("{}\n<tt>{}</tt>", esc(desc), esc(&key))
    };
    let haystack = format!("{title} {desc} {key}").to_lowercase();
    let keys = leaf.path.clone();

    let widget: gtk::Widget = match (&leaf.value, meta.and_then(|m| m.hint.as_ref())) {
        // Free text where a number is also fine (frame rate limit, quality).
        (_, Some(Hint::TextOrNumber)) => {
            let shown = match &leaf.value {
                Yaml::String(s) => s.clone(),
                Yaml::Number(n) => n.to_string(),
                other => serde_yaml::to_string(other)
                .unwrap_or_default()
                .trim()
                .to_string(),
            };
            text_row(&title, &subtitle, &shown, true, keys, state, overlay)
        }
        (current, Some(Hint::Choice(options))) => {
            let current_label = match current {
                Yaml::Bool(true) => "on".to_string(),
                Yaml::Bool(false) => "off".to_string(),
                Yaml::String(s) => s.clone(),
                other => serde_yaml::to_string(other)
                .unwrap_or_default()
                .trim()
                .to_string(),
            };
            let preserve_bool = matches!(current, Yaml::Bool(_));
            let mut choices: Vec<String> = options.iter().map(|s| (*s).to_string()).collect();
            if !current_label.is_empty()
                && !choices
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&current_label))
                {
                    choices.push(current_label.clone());
                }
                let refs: Vec<&str> = choices.iter().map(String::as_str).collect();
            let row = adw::ComboRow::builder()
            .title(esc(&title))
            .subtitle(&subtitle)
            .model(&gtk::StringList::new(&refs))
            .build();
            let selected = choices
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&current_label))
            .unwrap_or(0) as u32;
            row.set_selected(selected);
            let (state, overlay) = (state.clone(), overlay.clone());
            row.connect_selected_notify(move |r| {
                if let Some(choice) = choices.get(r.selected() as usize) {
                    let new_val = if preserve_bool {
                        match choice.to_lowercase().as_str() {
                            "on" | "true" | "1" => Yaml::Bool(true),
                                        "off" | "false" | "0" => Yaml::Bool(false),
                                        _ => Yaml::String(choice.clone()),
                        }
                    } else {
                        Yaml::String(choice.clone())
                    };
                    commit(&state, &keys, new_val, &overlay);
                }
            });
            row.upcast()
        }
        (Yaml::Bool(b), _) => {
            let row = adw::SwitchRow::builder()
            .title(esc(&title))
            .subtitle(&subtitle)
            .active(*b)
            .build();
            let (state, overlay) = (state.clone(), overlay.clone());
            row.connect_active_notify(move |r| {
                commit(&state, &keys, Yaml::Bool(r.is_active()), &overlay);
            });
            row.upcast()
        }
        (Yaml::Number(n), _) => {
            let is_int = n.is_i64() || n.is_u64();
            let value = n.as_f64().unwrap_or(0.0);
            let (lower, upper, step, digits) = if is_int {
                (-1_000_000.0, 1_000_000_000.0, 1.0, 0)
            } else {
                (-1_000_000.0, 1_000_000_000.0, 0.1, 2)
            };
            let adj = gtk::Adjustment::new(value, lower, upper, step, step * 10.0, 0.0);
            let row = adw::SpinRow::new(Some(&adj), step, digits);
            row.set_title(&esc(&title));
            row.set_subtitle(&subtitle);
            let (state, overlay) = (state.clone(), overlay.clone());
            row.connect_value_notify(move |r| {
                let v = r.value();
                let new = if is_int {
                    Yaml::Number(serde_yaml::Number::from(v.round() as i64))
                } else {
                    Yaml::Number(serde_yaml::Number::from(v))
                };
                commit(&state, &keys, new, &overlay);
            });
            row.upcast()
        }
        (Yaml::String(s), _) => text_row(&title, &subtitle, s, false, keys, state, overlay),
        (Yaml::Null, _) => text_row(&title, &subtitle, "", false, keys, state, overlay),
        (other, _) => {
            let shown = serde_yaml::to_string(other)
            .unwrap_or_default()
            .trim()
            .replace('\n', ", ");
            let row = adw::ActionRow::builder()
            .title(esc(&title))
            .subtitle(format!(
                "{}\nList value, edit it under Advanced → config.yaml.\n<tt>{}</tt>",
                esc(&shown),
                              esc(&key)
            ))
            .build();
            row.upcast()
        }
    };
    (widget, haystack)
}

fn text_row(
    title: &str,
    subtitle: &str,
    shown: &str,
    number_ok: bool,
    keys: Vec<String>,
    state: &YamlState,
    overlay: &adw::ToastOverlay,
) -> gtk::Widget {
    let row = adw::EntryRow::builder().title(esc(title)).build();
    row.set_text(shown);
    row.set_show_apply_button(true);
    row.set_tooltip_markup(Some(subtitle));
    let (state, overlay) = (state.clone(), overlay.clone());
    row.connect_apply(move |r| {
        let text = r.text().to_string();
        let new = if text.is_empty() {
            Yaml::Null
        } else if number_ok {
            match text.trim().parse::<i64>() {
                Ok(n) => Yaml::Number(serde_yaml::Number::from(n)),
                      Err(_) => Yaml::String(text),
            }
        } else {
            Yaml::String(text)
        };
        commit(&state, &keys, new, &overlay);
    });
    row.upcast()
}

fn settings_page(
    cfg: Rc<RefCell<LauncherCfg>>,
    overlay: &adw::ToastOverlay,
) -> (gtk::Widget, Rc<dyn Fn()>) {
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search settings"));
    search.set_margin_top(10);
    search.set_margin_bottom(4);
    search.set_margin_start(12);
    search.set_margin_end(12);

    let page = adw::PreferencesPage::new();
    page.set_vexpand(true);

    // --- launcher options (static)
    let launch_group = adw::PreferencesGroup::builder()
    .title("Launcher")
    .description("How the Play button starts Mocktail.")
    .build();
    let command = adw::EntryRow::builder().title("Command").build();
    command.set_text(&cfg.borrow().command);
    let wrapper = adw::EntryRow::builder()
    .title("Wrapper (optional, e.g. gamemoderun)")
    .build();
    wrapper.set_text(&cfg.borrow().wrapper);
    launch_group.add(&command);
    launch_group.add(&wrapper);

    let env_buffer = gtk::TextBuffer::new(None);
    env_buffer.set_text(&cfg.borrow().env);
    let env_label = gtk::Label::new(Some("Environment variables, one KEY=VALUE per line"));
    env_label.set_xalign(0.0);
    env_label.set_margin_top(8);
    env_label.add_css_class("dim-label");
    launch_group.add(&env_label);
    launch_group.add(&text_card(&env_buffer, 80));

    let save_launch = gtk::Button::with_label("Save launcher options");
    save_launch.add_css_class("suggested-action");
    launch_group.add(&button_row(&[&save_launch]));
    {
        let (command, wrapper, env_buffer, overlay, cfg) = (
            command.clone(),
                                                            wrapper.clone(),
                                                            env_buffer.clone(),
                                                            overlay.clone(),
                                                            cfg.clone(),
        );
        save_launch.connect_clicked(move |_| {
            {
                let mut c = cfg.borrow_mut();
                c.command = command.text().to_string();
                c.wrapper = wrapper.text().to_string();
                c.env = buffer_text(&env_buffer);
            }
            match cfg.borrow().save() {
                Ok(()) => toast(&overlay, "Launcher options saved"),
                                    Err(e) => toast(&overlay, &format!("Not saved: {e}")),
            }
        });
    }
    page.add(&launch_group);

    // --- generated from config.yaml
    let state: YamlState = Rc::new(RefCell::new(Yaml::Null));
    let groups: Rc<RefCell<Vec<adw::PreferencesGroup>>> = Rc::new(RefCell::new(Vec::new()));
    let items: Rc<RefCell<Vec<Item>>> = Rc::new(RefCell::new(Vec::new()));

    let apply_filter: Rc<dyn Fn()> = Rc::new({
        let (search, groups, items) = (search.clone(), groups.clone(), items.clone());
        move || {
            let q = search.text().to_lowercase();
            let q = q.trim();
            let items = items.borrow();
            let groups = groups.borrow();
            let mut any = vec![false; groups.len()];
            for it in items.iter() {
                let show = q.is_empty() || it.haystack.contains(q);
                it.widget.set_visible(show);
                if show {
                    any[it.group] = true;
                }
            }
            for (g, shown) in groups.iter().zip(any) {
                g.set_visible(shown || q.is_empty());
            }
        }
    });
    {
        let f = apply_filter.clone();
        search.connect_search_changed(move |_| f());
    }

    let reload: Rc<dyn Fn()> = Rc::new({
        let (page, state, groups, items, overlay, apply_filter) = (
            page.clone(),
                                                                   state.clone(),
                                                                   groups.clone(),
                                                                   items.clone(),
                                                                   overlay.clone(),
                                                                   apply_filter.clone(),
        );
        move || {
            for g in groups.borrow_mut().drain(..) {
                page.remove(&g);
            }
            items.borrow_mut().clear();

            let notice = |msg: &str| {
                let g = adw::PreferencesGroup::builder().title("Mocktail config").build();
                let row = adw::ActionRow::builder().title(esc(msg)).build();
                g.add(&row);
                page.add(&g);
                groups.borrow_mut().push(g);
            };

            let text = match fs::read_to_string(config_path()) {
                Ok(t) => t,
                                       Err(_) => {
                                           notice("No config.yaml yet. Start Mocktail once so it creates one.");
                                           return;
                                       }
            };
            let parsed: Yaml = match serde_yaml::from_str(&text) {
                Ok(v) => v,
                                       Err(e) => {
                                           notice(&format!(
                                               "config.yaml has a syntax error: {e}. Fix it under Advanced."
                                           ));
                                           return;
                                       }
            };
            *state.borrow_mut() = parsed.clone();

            let mut leaves = Vec::new();
            collect_leaves(&mut Vec::new(), &parsed, &mut leaves);

            let mut order: Vec<String> = Vec::new();
            for leaf in &leaves {
                if leaf.path.len() == 1 && leaf.path[0].contains("version") {
                    continue;
                }
                let g = if leaf.path.len() == 1 {
                    "General".to_string()
                } else {
                    leaf.path[0].clone()
                };
                let gi = match order.iter().position(|x| x == &g) {
                    Some(i) => i,
                                       None => {
                                           order.push(g.clone());
                                           let group = adw::PreferencesGroup::builder().title(pretty(&g)).build();
                                           page.add(&group);
                                           groups.borrow_mut().push(group);
                                           order.len() - 1
                                       }
                };
                let (widget, haystack) = make_row(leaf, &state, &overlay);
                let group = groups.borrow()[gi].clone();
                group.add(&widget);
                items.borrow_mut().push(Item {
                    widget,
                    haystack,
                    group: gi,
                });
            }
            if leaves.is_empty() {
                notice("config.yaml has no settings in it.");
            }
            apply_filter();
        }
    });
    reload();

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&search);
    root.append(&page);
    (root.upcast(), reload)
}

// ---------------------------------------------------------------- Advanced

fn file_editor_group(
    title: &str,
    description: &str,
    path: PathBuf,
    kind: Kind,
    overlay: &adw::ToastOverlay,
) -> (adw::PreferencesGroup, Rc<dyn Fn()>) {
    let group = adw::PreferencesGroup::builder()
    .title(title)
    .description(description)
    .build();

    let buffer = gtk::TextBuffer::new(None);
    group.add(&text_card(&buffer, 200));
    let reload_btn = gtk::Button::with_label("Reload");
    let save = gtk::Button::with_label("Save");
    save.add_css_class("suggested-action");
    group.add(&button_row(&[&reload_btn, &save]));

    let reload: Rc<dyn Fn()> = Rc::new({
        let (buffer, path) = (buffer.clone(), path.clone());
        move || buffer.set_text(&fs::read_to_string(&path).unwrap_or_default())
    });
    reload();

    {
        let (reload, overlay) = (reload.clone(), overlay.clone());
        reload_btn.connect_clicked(move |_| {
            reload();
            toast(&overlay, "Reloaded from disk");
        });
    }
    {
        let (buffer, overlay, path) = (buffer.clone(), overlay.clone(), path.clone());
        save.connect_clicked(move |_| {
            let text = buffer_text(&buffer);
            match validate(kind, &text).and_then(|_| write_with_backup(&path, &text)) {
                Ok(()) => toast(&overlay, "Saved (previous version kept as .bak)"),
                             Err(e) => toast(&overlay, &format!("Not saved: {e}")),
            }
        });
    }
    (group, reload)
}

type FlagMap = Rc<RefCell<serde_json::Map<String, serde_json::Value>>>;

fn fflags_path() -> PathBuf {
    mocktail_config_dir().join("fflags.json")
}

fn save_flags(flags: &FlagMap, overlay: &adw::ToastOverlay) -> bool {
    let text = match serde_json::to_string_pretty(&serde_json::Value::Object(flags.borrow().clone()))
    {
        Ok(t) => t,
        Err(e) => {
            toast(overlay, &format!("Not saved: {e}"));
            return false;
        }
    };
    match write_with_backup(&fflags_path(), &text) {
        Ok(()) => {
            toast_short(overlay, "Saved");
            true
        }
        Err(e) => {
            toast(overlay, &format!("Not saved: {e}"));
            false
        }
    }
}

fn fflags_group(overlay: &adw::ToastOverlay) -> (adw::PreferencesGroup, Rc<dyn Fn()>) {
    let group = adw::PreferencesGroup::builder()
    .title("FFlag overrides")
    .description(
        "Roblox fast flags from fflags.json, applied on the next launch. \
Press Enter or the check mark to save a value.",
    )
    .build();
    let filter = gtk::SearchEntry::new();
    filter.set_placeholder_text(Some("Filter flags"));
    filter.set_margin_bottom(6);
    group.add(&filter);

    let flags: FlagMap = Rc::new(RefCell::new(serde_json::Map::new()));
    let rows: Rc<RefCell<Vec<(adw::EntryRow, String)>>> = Rc::new(RefCell::new(Vec::new()));

    let new_name = adw::EntryRow::builder().title("New flag name").build();
    let new_value = adw::EntryRow::builder().title("Value").build();
    let add_btn = gtk::Button::with_label("Add flag");
    add_btn.add_css_class("suggested-action");

    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let reload: Rc<dyn Fn()> = Rc::new({
        let (group, flags, rows, overlay, filter, rebuild) = (
            group.clone(),
                                                              flags.clone(),
                                                              rows.clone(),
                                                              overlay.clone(),
                                                              filter.clone(),
                                                              rebuild.clone(),
        );
        move || {
            for (row, _) in rows.borrow_mut().drain(..) {
                group.remove(&row);
            }
            let parsed: serde_json::Map<String, serde_json::Value> =
            fs::read_to_string(fflags_path())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| match v {
                serde_json::Value::Object(m) => Some(m),
                      _ => None,
            })
            .unwrap_or_default();
            *flags.borrow_mut() = parsed;

            let names: Vec<String> = flags.borrow().keys().cloned().collect();
            for name in names {
                let current = flags.borrow().get(&name).cloned().unwrap_or_default();
                let row = adw::EntryRow::builder().title(esc(&name)).build();
                row.set_text(&json_display(&current));
                row.set_show_apply_button(true);

                {
                    let (flags, overlay, name) = (flags.clone(), overlay.clone(), name.clone());
                    row.connect_apply(move |r| {
                        let old = flags.borrow().get(&name).cloned().unwrap_or_default();
                        let new = coerce_json(&old, &r.text());
                        flags.borrow_mut().insert(name.clone(), new);
                        save_flags(&flags, &overlay);
                    });
                }
                let del = gtk::Button::from_icon_name("user-trash-symbolic");
                del.add_css_class("flat");
                del.set_valign(gtk::Align::Center);
                del.set_tooltip_text(Some("Remove this flag"));
                {
                    let (flags, overlay, name, rebuild) =
                    (flags.clone(), overlay.clone(), name.clone(), rebuild.clone());
                    del.connect_clicked(move |_| {
                        flags.borrow_mut().remove(&name);
                        if save_flags(&flags, &overlay) {
                            if let Some(f) = rebuild.borrow().as_ref() {
                                f();
                            }
                        }
                    });
                }
                row.add_suffix(&del);
                group.add(&row);
                rows.borrow_mut().push((row, name.to_lowercase()));
            }
            let q = filter.text().to_lowercase();
            for (row, name) in rows.borrow().iter() {
                row.set_visible(q.is_empty() || name.contains(q.trim()));
            }
        }
    });
    *rebuild.borrow_mut() = Some(reload.clone());

    {
        let rows = rows.clone();
        filter.connect_search_changed(move |f| {
            let q = f.text().to_lowercase();
            for (row, name) in rows.borrow().iter() {
                row.set_visible(q.is_empty() || name.contains(q.trim()));
            }
        });
    }

    group.add(&new_name);
    group.add(&new_value);
    group.add(&button_row(&[&add_btn]));
    {
        let (flags, overlay, reload, new_name, new_value) = (
            flags.clone(),
                                                             overlay.clone(),
                                                             reload.clone(),
                                                             new_name.clone(),
                                                             new_value.clone(),
        );
        add_btn.connect_clicked(move |_| {
            let name = new_name.text().trim().to_string();
            if name.is_empty() {
                toast(&overlay, "Type a flag name first");
                return;
            }
            flags
            .borrow_mut()
            .insert(name, serde_json::Value::String(new_value.text().to_string()));
            if save_flags(&flags, &overlay) {
                new_name.set_text("");
                new_value.set_text("");
                reload();
            }
        });
    }

    reload();
    (group, reload)
}

fn advanced_page(overlay: &adw::ToastOverlay) -> (gtk::Widget, Rc<dyn Fn()>) {
    let page = adw::PreferencesPage::new();

    let (flags, reload_flags) = fflags_group(overlay);
    page.add(&flags);

    let (raw_cfg, reload_cfg) = file_editor_group(
        "config.yaml (raw)",
                                                  "The full file. Mocktail refuses to start on keys it doesn't know. \
Only syntax is checked here. Saving keeps a .bak copy.",
config_path(),
                                                  Kind::Yaml,
                                                  overlay,
    );
    page.add(&raw_cfg);

    let (raw_flags, reload_raw_flags) = file_editor_group(
        "fflags.json (raw)",
                                                          "A JSON object of flag names and values.",
                                                          fflags_path(),
                                                          Kind::JsonObject,
                                                          overlay,
    );
    page.add(&raw_flags);

    let reload_all: Rc<dyn Fn()> = Rc::new(move || {
        reload_flags();
        reload_cfg();
        reload_raw_flags();
    });
    (page.upcast(), reload_all)
}

// ---------------------------------------------------------------- window

fn build_ui(app: &adw::Application) {
    let _ = fs::create_dir_all(state_dir());
    let cfg = Rc::new(RefCell::new(LauncherCfg::load()));

    let overlay = adw::ToastOverlay::new();
    let stack = adw::ViewStack::new();

    stack.add_titled_with_icon(
        &play_page(cfg.clone()),
                               Some("play"),
                               "Play",
                               "media-playback-start-symbolic",
    );
    stack.add_titled_with_icon(
        &plugins_page(cfg.clone(), &overlay),
                               Some("plugins"),
                               "Plugins",
                               "application-x-addon-symbolic",
    );
    let (settings, reload_settings) = settings_page(cfg.clone(), &overlay);
    stack.add_titled_with_icon(
        &settings,
        Some("settings"),
                               "Settings",
                               "emblem-system-symbolic",
    );
    let (advanced, reload_advanced) = advanced_page(&overlay);
    stack.add_titled_with_icon(
        &advanced,
        Some("advanced"),
                               "Advanced",
                               "document-edit-symbolic",
    );

    stack.connect_visible_child_name_notify(move |s| match s.visible_child_name().as_deref() {
        Some("settings") => reload_settings(),
                                            Some("advanced") => reload_advanced(),
                                            _ => {}
    });

    let switcher = adw::ViewSwitcher::builder()
    .stack(&stack)
    .policy(adw::ViewSwitcherPolicy::Wide)
    .build();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&switcher));

    overlay.set_child(Some(&stack));
    overlay.set_vexpand(true);

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&overlay);

    let window = adw::ApplicationWindow::builder()
    .application(app)
    .title("Lunartail")
    .default_width(760)
    .default_height(720)
    .content(&root)
    .build();
    window.present();
}

/// `lunartail --run-plugin <id> [hook]`: run one Cordial plugin hook from the
/// terminal using the granted capabilities. For testing.
fn cli_run_plugin(args: &[String]) -> glib::ExitCode {
    let Some(id) = args.first() else {
        eprintln!("usage: lunartail --run-plugin <id> [pre_launch|post_exit]");
        return glib::ExitCode::FAILURE;
    };
    let hook = args.get(1).map(String::as_str).unwrap_or("pre_launch");
    let cfg = LauncherCfg::load();
    let Some(p) = load_plugins().into_iter().find(|p| &p.manifest.id == id) else {
        eprintln!("no Cordial plugin with id “{id}”");
        return glib::ExitCode::FAILURE;
    };
    let grants = effective_grants(&cfg, &p);
    println!(
        "running “{}” ({hook}) with grants: {grants:?}",
             p.manifest.name
    );
    match run_plugin(&p, hook, &grants) {
        Ok(()) => {
            println!("ok");
            glib::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("failed: {e}");
            glib::ExitCode::FAILURE
        }
    }
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--run-plugin") {
        return cli_run_plugin(&args[2..]);
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}
