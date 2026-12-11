use ardia_state::downloads::{Download, DownloadState};
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, DownloadId};
use gpui::{Bounds, Pixels, TestAppContext, px};

use super::support::Browser;
use crate::host::{PendingUpdate, UpdateCommand};
use crate::mock::HostCall;

const WINDOWED_TILE_TOP: f32 = 54.0;
const FULL_SCREEN_TILE_TOP: f32 = 17.0;

struct DrawnAsMac;

impl DrawnAsMac {
    fn new() -> Self {
        crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Mac));
        DrawnAsMac
    }
}

impl Drop for DrawnAsMac {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

fn finished_download() -> Download {
    Download {
        id: DownloadId::new("d-1"),
        url: "https://example.com/file.zip".into(),
        filename: "file.zip".into(),
        path: "/tmp/file.zip".into(),
        state: DownloadState::Finished,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: "application/zip".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

fn pinned_browser(cx: &mut TestAppContext) -> (Browser, &'static str) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("addressBar", "toolbar"),
            from_sync: false,
        },
    );
    let tab = browser.new_tab(cx, "https://pinned.test/");
    browser.act(
        cx,
        Action::SetPin {
            tab: tab.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    browser.new_tab(cx, "https://open.test/");
    browser.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(finished_download()),
        },
    );
    let tile = Box::leak(format!("tile:{tab}").into_boxed_str());
    (browser, tile)
}

fn rest(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn toggle_window_full_screen(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, _| window.toggle_fullscreen())
        .expect("open");
    rest(browser, cx);
}

fn shown(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Bounds<Pixels> {
    browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
}

fn assert_in_the_footer(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let footer = shown(browser, cx, "sidebar-footer");
    let button = shown(browser, cx, selector);
    assert!(
        button.origin.y >= footer.origin.y && button.bottom() <= footer.bottom(),
        "{selector} {button:?} sits in the footer {footer:?}"
    );
}

#[gpui::test]
fn full_screen_moves_the_pinned_tiles_up_and_downloads_to_the_footer(cx: &mut TestAppContext) {
    let _mac = DrawnAsMac::new();
    let (browser, tile) = pinned_browser(cx);
    rest(&browser, cx);
    assert_eq!(shown(&browser, cx, tile).origin.y, px(WINDOWED_TILE_TOP));
    assert!(shown(&browser, cx, "downloads-button").bottom() <= px(WINDOWED_TILE_TOP));
    assert!(browser.bounds(cx, "sidebar-footer").is_none());

    toggle_window_full_screen(&browser, cx);
    assert_eq!(shown(&browser, cx, tile).origin.y, px(FULL_SCREEN_TILE_TOP));
    assert_in_the_footer(&browser, cx, "downloads-button");

    browser.click(cx, "downloads-button");
    rest(&browser, cx);
    let button = shown(&browser, cx, "downloads-button");
    let popover = shown(&browser, cx, "downloads-popover");
    assert!(
        popover.bottom() <= button.origin.y && popover.bottom() > button.origin.y - px(40.0),
        "the panel {popover:?} hangs above the footer button {button:?}"
    );
    browser.keys(cx, "escape");

    toggle_window_full_screen(&browser, cx);
    assert_eq!(shown(&browser, cx, tile).origin.y, px(WINDOWED_TILE_TOP));
    assert!(shown(&browser, cx, "downloads-button").bottom() <= px(WINDOWED_TILE_TOP));
    assert!(browser.bounds(cx, "sidebar-footer").is_none());
}

#[gpui::test]
fn an_update_that_arrives_in_full_screen_joins_downloads_without_moving_the_tiles(
    cx: &mut TestAppContext,
) {
    let _mac = DrawnAsMac::new();
    let (browser, tile) = pinned_browser(cx);
    toggle_window_full_screen(&browser, cx);
    browser.host.set_pending_update(Some(PendingUpdate {
        version: "0.2.51 Nightly 2".into(),
        downloaded: true,
    }));
    rest(&browser, cx);
    assert_eq!(shown(&browser, cx, tile).origin.y, px(FULL_SCREEN_TILE_TOP));
    assert_in_the_footer(&browser, cx, "update-button");
    assert_in_the_footer(&browser, cx, "downloads-button");
    let update = shown(&browser, cx, "update-button");
    let downloads = shown(&browser, cx, "downloads-button");
    assert!(
        update.origin.x >= downloads.right(),
        "{update:?} sits beside {downloads:?}"
    );
    browser.click(cx, "update-button");
    assert!(
        browser
            .host
            .calls()
            .contains(&HostCall::Update(UpdateCommand::Install))
    );

    toggle_window_full_screen(&browser, cx);
    assert!(shown(&browser, cx, "update-button").bottom() <= px(WINDOWED_TILE_TOP));
}

#[gpui::test]
fn full_screen_keeps_a_header_that_shows_the_profile(cx: &mut TestAppContext) {
    let _mac = DrawnAsMac::new();
    let (browser, tile) = pinned_browser(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("sidebarWidth", 240.0),
            from_sync: false,
        },
    );
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        },
    );
    toggle_window_full_screen(&browser, cx);
    assert_eq!(shown(&browser, cx, tile).origin.y, px(WINDOWED_TILE_TOP));
    assert!(shown(&browser, cx, "downloads-button").bottom() <= px(WINDOWED_TILE_TOP));
    assert!(shown(&browser, cx, "profile-indicator").bottom() <= px(WINDOWED_TILE_TOP));
}
