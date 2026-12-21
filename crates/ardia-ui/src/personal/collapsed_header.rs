use ardia_state::BrowserState;
use ardia_state::model::EffectiveLayout;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_theme::layout::sidebar;

use crate::window::caption_buttons::{Spot, WindowFrame, placement, platform};
use crate::window::layout::ChromeLayout;

const COLLAPSED_HEADER_MIN: f32 = 6.0;

pub fn apply(
    layout: ChromeLayout,
    has_sidebar: bool,
    state: &BrowserState,
    window: &str,
) -> ChromeLayout {
    let profile_indicator = state
        .window(window)
        .is_some_and(|window| indicator_in_header(state, window));
    collapse(layout, has_sidebar, profile_indicator)
}

pub fn is_collapsed(layout: &ChromeLayout) -> bool {
    may_give_up_its_header(layout) && layout.header == collapsed_height(layout)
}

fn may_give_up_its_header(layout: &ChromeLayout) -> bool {
    layout.window_frame.full_screen && !layout.trailing && layout.layout == EffectiveLayout::Sidebar
}

fn collapsed_height(layout: &ChromeLayout) -> f32 {
    layout.frame.inset.max(COLLAPSED_HEADER_MIN)
}

fn collapse(mut layout: ChromeLayout, has_sidebar: bool, profile_indicator: bool) -> ChromeLayout {
    let header_holds_nothing = may_give_up_its_header(&layout)
        && has_sidebar
        && !profile_indicator
        && !sidebar_holds_controls(layout.window_frame);
    if header_holds_nothing {
        layout.header = collapsed_height(&layout);
        layout.first_row_top = layout.header + (sidebar::PINNED_TOP - sidebar::HEADER);
    }
    layout
}

fn sidebar_holds_controls(frame: WindowFrame) -> bool {
    !placement(platform(), Spot::DiaSidebar, false, frame)
        .spot
        .is_empty()
}

fn indicator_in_header(state: &BrowserState, window: &BrowserWindow) -> bool {
    !ardia_theme::theme_look::hides("profile")
        && (window.kind == WindowKind::Incognito || state.profile_order.len() >= 2)
}

#[cfg(test)]
mod tests {
    use ardia_state::shortcuts::Platform;

    use super::*;
    use crate::window::caption_buttons::draw_as;
    use crate::window::layout::{LayoutInput, WINDOW_CORNER_RADIUS, chrome_layout};

    struct DrawnAs;

    impl DrawnAs {
        fn new(platform: Platform) -> Self {
            draw_as(Some(platform));
            DrawnAs
        }
    }

    impl Drop for DrawnAs {
        fn drop(&mut self) {
            draw_as(None);
        }
    }

    fn input(layout: EffectiveLayout, inset: f32) -> LayoutInput {
        LayoutInput {
            width: 1512.0,
            height: 949.0,
            layout,
            inset,
            sidebar_width: 190.0,
            trailing: false,
            dock: 1.0,
            peek: 0.0,
            compact: false,
            full_screen: false,
            titled_by_desktop: false,
            page_full_screen: false,
            has_sidebar: true,
            address: crate::window::layout::AddressChrome::Field,
            window_radius: WINDOW_CORNER_RADIUS,
            window_edge_radius: WINDOW_CORNER_RADIUS,
        }
    }

    fn laid(input: LayoutInput, profile_indicator: bool) -> ChromeLayout {
        collapse(chrome_layout(input), input.has_sidebar, profile_indicator)
    }

    #[test]
    fn a_full_screen_sidebar_gives_up_a_header_that_holds_nothing() {
        let _mac = DrawnAs::new(Platform::Mac);
        for (inset, compact, header, first_row_top) in [
            (9.0, false, 9.0, 17.0),
            (9.0, true, 9.0, 17.0),
            (0.0, false, 6.0, 14.0),
            (12.0, false, 12.0, 20.0),
        ] {
            let mut full = input(EffectiveLayout::Sidebar, inset);
            full.compact = compact;
            full.full_screen = true;
            let out = laid(full, false);
            assert!(is_collapsed(&out), "{inset} {compact}");
            assert_eq!(
                (out.header, out.first_row_top),
                (header, first_row_top),
                "{inset} {compact}"
            );
            full.full_screen = false;
            let windowed = laid(full, false);
            assert!(!is_collapsed(&windowed));
            assert!(windowed.first_row_top > out.first_row_top);
        }
    }

    #[test]
    fn a_full_screen_sidebar_keeps_a_header_that_is_in_use() {
        let _mac = DrawnAs::new(Platform::Mac);
        let full = LayoutInput {
            full_screen: true,
            ..input(EffectiveLayout::Sidebar, 9.0)
        };
        for (label, kept, profile_indicator) in [
            ("the profile indicator", full, true),
            (
                "a right sidebar",
                LayoutInput {
                    trailing: true,
                    ..full
                },
                false,
            ),
            (
                "the address bar in the sidebar",
                LayoutInput {
                    layout: EffectiveLayout::ArcSidebar,
                    ..full
                },
                false,
            ),
            (
                "tabs on top",
                LayoutInput {
                    layout: EffectiveLayout::TopStrip,
                    ..full
                },
                false,
            ),
            (
                "no sidebar",
                LayoutInput {
                    has_sidebar: false,
                    ..full
                },
                false,
            ),
        ] {
            let out = laid(kept, profile_indicator);
            assert!(!is_collapsed(&out), "{label}");
            assert_eq!(out, chrome_layout(kept), "{label}");
        }
    }

    #[test]
    fn a_full_screen_sidebar_that_holds_window_controls_keeps_its_header() {
        for platform in [Platform::Linux, Platform::Windows] {
            let _drawn = DrawnAs::new(platform);
            let full = LayoutInput {
                full_screen: true,
                ..input(EffectiveLayout::Sidebar, 9.0)
            };
            let out = laid(full, false);
            assert!(!is_collapsed(&out), "{platform:?}");
            assert_eq!(out, chrome_layout(full), "{platform:?}");
        }
    }

    #[test]
    fn a_peeking_full_screen_sidebar_gives_up_its_empty_header_too() {
        let _mac = DrawnAs::new(Platform::Mac);
        let mut full = input(EffectiveLayout::Sidebar, 9.0);
        full.full_screen = true;
        full.dock = 0.0;
        full.peek = 1.0;
        let peeking = laid(full, false);
        assert!(peeking.peek.is_some() && is_collapsed(&peeking));
        assert_eq!((peeking.header, peeking.first_row_top), (9.0, 17.0));
        full.page_full_screen = true;
        let over_a_page = laid(full, false);
        assert_eq!(
            (over_a_page.header, over_a_page.first_row_top),
            (COLLAPSED_HEADER_MIN, 14.0)
        );
    }

    #[test]
    fn a_header_something_else_shortened_is_not_taken_for_ours() {
        let _mac = DrawnAs::new(Platform::Mac);
        for (full_screen, trailing) in [(true, true), (false, false), (false, true)] {
            let mut short = chrome_layout(LayoutInput {
                full_screen,
                trailing,
                ..input(EffectiveLayout::Sidebar, 9.0)
            });
            short.header = 9.0;
            assert!(!is_collapsed(&short), "{full_screen} {trailing}");
        }
    }

    #[test]
    fn a_header_the_layout_built_never_reads_as_collapsed() {
        let _mac = DrawnAs::new(Platform::Mac);
        for inset in [0.0, 6.0, 9.0, 12.0, 24.0, 48.0] {
            for layout in [
                EffectiveLayout::Sidebar,
                EffectiveLayout::ArcSidebar,
                EffectiveLayout::TopStrip,
            ] {
                for (compact, has_sidebar) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    for full_screen in [false, true] {
                        let built = chrome_layout(LayoutInput {
                            compact,
                            has_sidebar,
                            full_screen,
                            ..input(layout, inset)
                        });
                        assert!(
                            !is_collapsed(&built),
                            "{inset} {layout:?} {compact} {has_sidebar} {full_screen}"
                        );
                    }
                }
            }
        }
    }
}
