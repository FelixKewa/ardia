import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src/ardia/linux'


def body(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n  }\n', start)]


class AppExtensionViewTests(unittest.TestCase):
    def setUp(self):
        self.host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.view = (LINUX / 'ac_linux_app_extension_view.cc').read_text()

    def test_a_toolbar_click_runs_reads_and_opens_through_the_app_host(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        for op, helper in (('executeExtensionAction', 'ardia::LinuxExecuteExtensionAction('),
                           ('actionStates', 'ardia::LinuxExtensionActionStates('),
                           ('sidePanelUrl', 'ardia::LinuxExtensionSidePanelUrl(')):
            self.assertIn(f'op == "{op}"', tab_op)
            self.assertLess(tab_op.index(f'op == "{op}"'), tab_op.index(helper))
        window_op = body(self.host, 'void DispatchWindowOp(')
        self.assertIn('op == "openExtensionView"', window_op)
        self.assertLess(window_op.index('op == "openExtensionView"'), window_op.index('reply.SendError("unsupported")'))

    def test_the_view_belongs_to_the_page_that_asked_for_it_in_a_split_window(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        self.assertLess(tab_op.index('ardia::LinuxExecuteExtensionAction('),
                        tab_op.index('NoteExtensionViewBrowser(BrowserOf(contents))'))
        side_panel = tab_op[tab_op.index('op == "sidePanelUrl"'):]
        self.assertLess(side_panel.index('ardia::LinuxExtensionSidePanelUrl('),
                        side_panel.index('NoteExtensionViewBrowser(BrowserOf(contents))'))
        shown = body(self.host, 'Browser* ShownBrowserIn(')
        self.assertLess(shown.index('extension_view_browsers_.find(window_handle)'),
                        shown.index('for (const auto& [browser, hosted] : hosted_)'))
        self.assertIn('acted->second->GetProfile() == profile', shown)
        closed = body(self.host, 'void OnBrowserClosed(')
        self.assertIn('extension_view_browsers_', closed)
        self.assertIn('extension_view_browsers_.erase(window_handle)', body(self.host, 'void DetachWindow('))

    def test_an_extension_view_key_answers_its_own_native_view_before_any_tab_lookup(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        self.assertLess(tab_op.index('extension_views_.find(key)'), tab_op.index('FindTab(key)'))
        view_op = body(self.host, 'void DispatchExtensionViewOp(')
        self.assertIn('op == "nativeView"', view_op)
        self.assertIn('WaylandSurfaceOfNative(native)', view_op)
        self.assertIn('X11WindowOfNative(native)', view_op)

    def test_the_view_is_a_normal_window_wayland_hosts_like_a_page(self):
        self.assertIn('views::Widget::InitParams::TYPE_WINDOW)', self.view)
        self.assertNotIn('TYPE_WINDOW_FRAMELESS', self.view)
        self.assertIn('params.wayland_app_id = wayland_app_id', self.view)
        self.assertIn('views::NativeFrameView', self.view)
        build = self.view[self.view.index('void AppExtensionView::BuildWidget('):]
        build = build[:build.index('\n}\n')]
        self.assertNotIn('widget_->SetContentsView(', build)
        self.assertLess(build.index('delegate_->SetContentsView('), build.index('widget_->Init('))
        finish = body(self.host, 'void FinishOpenExtensionView(')
        self.assertIn('IsRunningOnWayland() ? kHostedPageWindowClass : nullptr', finish)
        self.assertLess(finish.index('ParkX11PageWindow('), finish.index('view->ShowInactive()'))
        place = body(self.host, 'base::DictValue PlaceNativePage(')
        self.assertLess(place.index('ExtensionViewWithSurface('), place.index('HostedBrowserWithSurface('))
        placed = body(self.host, 'base::DictValue PlaceExtensionView(')
        self.assertLess(placed.index('PlaceWaylandNative('), placed.index('hosted.view->ShowInactive()'))

    def test_a_view_closes_with_its_window_and_tells_the_app_when_chrome_closes_it(self):
        detach = body(self.host, 'void DetachWindow(')
        self.assertLess(detach.index('CloseExtensionViewsOf(window_handle)'), detach.index('for (auto& [browser, hosted] : hosted_)'))
        close = body(self.host, 'base::DictValue CloseTab(')
        self.assertLess(close.index('extension_views_.erase(key)'), close.index('FindTab(key)'))
        closed = body(self.host, 'void ExtensionViewClosed(')
        self.assertLess(closed.index('"windowClose"'), closed.index('extension_views_.erase(found)'))
        resized = body(self.host, 'void ExtensionViewResized(')
        self.assertIn('"preferredSize"', resized)
        for teardown in ('OnBrowserClosed', 'OnExtensionUnloaded', 'OnProfileWillBeDestroyed', 'OnShutdown',
                         'OnExtensionHostRegistryShutdown'):
            method = self.view[self.view.index(f'void AppExtensionView::{teardown}('):]
            method = method[:method.index('\n}\n')]
            self.assertIn('CloseNow();', method, teardown)
        self.assertRegex(self.view, re.compile(r'ClosedByChrome\([^)]*\) \{\n  CloseSoon\(\);'))
        destructor = self.view[self.view.index('AppExtensionView::~AppExtensionView('):]
        destructor = destructor[:destructor.index('\n}\n')]
        self.assertLess(destructor.index('DetachWaylandNative('), destructor.index('widget_->CloseNow()'))


if __name__ == '__main__':
    unittest.main()
