//! What the screens show and send, driven without a window or a server.

use super::super::*;
use egui::{Event as Input, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};

fn connected_tab() -> (
    Tab,
    mpsc::Sender<Event>,
    tokio::sync::mpsc::UnboundedReceiver<Job>,
) {
    let mut tab = Tab::new();
    tab.local_initial = false;
    let (worker, events, jobs) = Worker::fake();
    tab.worker = Some(worker);
    tab.connected = true;
    tab.remote_ready = true;
    tab.host = "box.example.com".into();
    tab.username = "alice".into();
    tab.profile = Some(profile());
    (tab, events, jobs)
}

fn profile() -> Profile {
    Profile {
        host: "box.example.com".into(),
        username: "alice".into(),
        port: 22,
        remote: String::new(),
    }
}

fn entry(name: &str, is_dir: bool) -> SftpEntry {
    SftpEntry {
        name: name.into(),
        size: 1,
        is_dir,
        mtime: None,
        atime: None,
    }
}

fn listing(path: &str, entries: Vec<SftpEntry>) -> Event {
    Event::Complete(Ok(Output::Listing {
        path: path.into(),
        entries,
    }))
}

fn texts(shape: &Shape, out: &mut Vec<(String, Pos2)>) {
    match shape {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
        Shape::Vec(all) => all.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

/// Draw the tab once and return every text with the middle of its place.
fn draw(
    ctx: &Context,
    tab: &mut Tab,
    prefs: &mut Preferences,
    events: Vec<Input>,
) -> Vec<(String, Pos2)> {
    let mut hosts = HostList::from_hosts(Vec::new());
    let rules = Rules::default();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let mut env = Env {
            prefs,
            hosts: &mut hosts,
            rules: &rules,
        };
        tab.ui(ui, SessionId(1), &mut env);
    });
    output.textures_delta.clear();
    let mut all = Vec::new();
    output.shapes.iter().for_each(|s| texts(&s.shape, &mut all));
    all
}

fn click(ctx: &Context, tab: &mut Tab, prefs: &mut Preferences, label: &str) {
    draw(ctx, tab, prefs, vec![]);
    let all = draw(ctx, tab, prefs, vec![]);
    let pos = all
        .iter()
        .rev()
        .find(|(t, _)| t == label)
        .unwrap_or_else(|| panic!("{label}: {all:?}"))
        .1;
    let button = |pressed| Input::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(ctx, tab, prefs, vec![Input::PointerMoved(pos)]);
    draw(ctx, tab, prefs, vec![button(true)]);
    draw(ctx, tab, prefs, vec![button(false)]);
}

fn poll_local(ctx: &Context, tab: &mut Tab) {
    for _ in 0..200 {
        tab.poll(ctx);
        if tab.local.waiting.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("local listing did not finish");
}

#[test]
fn a_selected_folder_is_not_left_out_of_an_upload_without_a_word() {
    let (mut tab, _events, mut jobs) = connected_tab();
    let row = |name: &str, directory| LocalEntry {
        path: PathBuf::from("/home/me").join(name),
        name: name.into(),
        directory,
        size: 1,
    };
    tab.local.rows = vec![row("photos", true), row("notes.txt", false)];
    tab.local.selection.indices = [0, 1].into();
    tab.upload();
    assert!(jobs.try_recv().is_err(), "nothing is sent");
    assert!(
        tab.error && tab.notice.contains("Folders"),
        "{:?}",
        tab.notice
    );
}

#[test]
fn a_listing_says_that_it_hides_names() {
    let ctx = Context::default();
    let (mut tab, events, _jobs) = connected_tab();
    events
        .send(listing("/logs", vec![entry("backup 12:30.log", false)]))
        .unwrap();
    tab.poll(&ctx);
    let mut prefs = Preferences::default();
    draw(&ctx, &mut tab, &mut prefs, vec![]);
    let all = draw(&ctx, &mut tab, &mut prefs, vec![]);
    assert!(all.iter().any(|(t, _)| t.contains("not shown")), "{all:?}");
    assert!(
        !all.iter()
            .any(|(t, p)| t == "This folder is empty." && p.x > 600.0)
    );
}

#[test]
fn a_missing_account_folder_is_still_reported_once_connected() {
    let ctx = Context::default();
    let (mut tab, events, _jobs) = connected_tab();
    tab.connected = false;
    tab.start_local = "/no/such/folder".into();
    tab.open_start_local(&ctx);
    poll_local(&ctx, &mut tab);
    assert!(tab.notice.contains("/no/such/folder"));
    events.send(Event::Connected).unwrap();
    tab.poll(&ctx);
    assert!(
        tab.notice.contains("/no/such/folder"),
        "notice: {:?}",
        tab.notice
    );
}

#[test]
fn a_missing_account_folder_does_not_leave_the_local_pane_blank() {
    let ctx = Context::default();
    let mut tab = Tab::new();
    // The program's folder (the crate root here) is not empty.
    tab.apply_account(
        &ctx,
        &SftpAccount {
            username: "alice".into(),
            remote_dir: String::new(),
            local_dir: "/no/such/folder".into(),
        },
    );
    poll_local(&ctx, &mut tab);
    poll_local(&ctx, &mut tab);
    assert!(
        !tab.local.rows.is_empty(),
        "{} is shown as empty",
        tab.local.path.display()
    );
}

#[test]
fn a_confirmed_delete_is_not_dropped_while_a_listing_runs() {
    let ctx = Context::default();
    let mut prefs = Preferences::default();
    let (mut tab, _events, mut jobs) = connected_tab();
    tab.confirmation = Some(Confirmation {
        heading: "Delete remote items?",
        message: String::new(),
        button: "Delete",
        job: Job::Remove(vec![("/alpha/old".into(), false)]),
    });
    // An sftp:// link to the same server arrives while the prompt is open.
    tab.open_folder("/beta");
    assert!(matches!(jobs.try_recv(), Ok(Job::List(_))));
    click(&ctx, &mut tab, &mut prefs, "Delete");
    let sent = matches!(jobs.try_recv(), Ok(Job::Remove(_)));
    assert!(
        sent || tab.confirmation.is_some() || !tab.notice.is_empty(),
        "delete dropped without a word"
    );
}

#[test]
fn a_finished_download_does_not_undo_local_navigation() {
    let ctx = Context::default();
    let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut tab, events, _jobs) = connected_tab();
    tab.local.path = old.path().canonicalize().unwrap();
    tab.activity = Some(Activity {
        label: "Downloading",
        progress: None,
    });
    // The new folder's listing has not come back yet.
    let (_slow, waiting) = mpsc::channel();
    tab.local.pending = Some(new.path().into());
    tab.local.waiting = Some(waiting);
    events
        .send(Event::Complete(Ok(Output::Change(
            "Downloaded 1 file(s).".into(),
        ))))
        .unwrap();
    tab.poll(&ctx);
    poll_local(&ctx, &mut tab);
    assert_eq!(tab.local.path, new.path().canonicalize().unwrap());
}

#[cfg(unix)]
#[test]
fn a_link_to_a_local_folder_is_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("real")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
    let (_, rows) = list_local(dir.path().into()).unwrap();
    assert!(rows.iter().find(|r| r.name == "link").unwrap().directory);
}

#[test]
fn a_failed_listing_does_not_leave_another_path_over_the_old_files() {
    let ctx = Context::default();
    let (mut tab, events, _jobs) = connected_tab();
    tab.open_folder("/alpha");
    events
        .send(listing("/alpha", vec![entry("a", false)]))
        .unwrap();
    tab.poll(&ctx);
    tab.open_folder("/beta");
    events
        .send(Event::Complete(Err(
            "Cannot list /beta: No such file".into()
        )))
        .unwrap();
    tab.poll(&ctx);
    // The files shown and every action are /alpha's.
    assert_eq!(
        (tab.remote_path.as_str(), tab.remote_input.as_str()),
        ("/alpha", "/alpha")
    );
}

#[test]
fn forget_removes_only_the_key_the_prompt_showed() {
    let ctx = Context::default();
    let mut tab = Tab::new();
    tab.local_initial = false;
    tab.profile = Some(profile());
    tab.key_change = Some(("SHA256:old".into(), "SHA256:new".into()));
    // Another tab has forgotten the old key and trusted the new one since.
    let mut prefs = Preferences::default();
    prefs
        .host_keys
        .insert(profile().endpoint(), "SHA256:new".into());
    click(&ctx, &mut tab, &mut prefs, "Forget saved key");
    assert!(tab.key_change.is_none(), "the button was clicked");
    assert!(tab.notice.contains("is kept"), "{}", tab.notice);
    assert_eq!(
        prefs
            .host_keys
            .get(&profile().endpoint())
            .map(String::as_str),
        Some("SHA256:new")
    );
}
