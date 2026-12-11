#include "ardia/linux/ac_linux_app_extension_view.h"

#include <memory>
#include <utility>

#include "ardia/linux/ac_linux_popup_geometry.h"
#include "ardia/linux/ac_linux_wayland_host.h"
#include "base/functional/bind.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/extensions/extension_view_host.h"
#include "chrome/browser/extensions/extension_view_host_factory.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "extensions/browser/extension_util.h"
#include "extensions/common/constants.h"
#include "extensions/common/extension.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_delegate.h"
#include "ui/views/window/native_frame_view.h"
#include "url/gurl.h"

namespace ardiacore::linux_app {

namespace {

namespace ext = ardia::linux_extensions;

constexpr int kParkedCoordinate = -32000;
constexpr gfx::Size kPopupMinimum(ext::kPopupMinWidth, ext::kPopupMinHeight);
constexpr gfx::Size kPopupMaximum(ext::kPopupMaxWidth, ext::kPopupMaxHeight);
constexpr gfx::Size kStartingSize(ext::kPopupMinWidth, ext::kPopupMinHeight);

}

std::unique_ptr<AppExtensionView> AppExtensionView::Open(
    Browser* browser,
    const GURL& url,
    AppExtensionViewKind kind,
    const char* wayland_app_id,
    Resized resized,
    base::OnceClosure closed) {
  if (!browser || browser->IsDeleteScheduled() ||
      !url.SchemeIs(extensions::kExtensionScheme)) {
    return nullptr;
  }
  Profile* profile = browser->GetProfile();
  const extensions::Extension* extension =
      extensions::ExtensionRegistry::Get(profile)->enabled_extensions().GetByID(
          std::string(url.host()));
  if (!extension ||
      (profile->IsOffTheRecord() &&
       !extensions::util::IsIncognitoEnabled(extension->id(), profile))) {
    return nullptr;
  }
  std::unique_ptr<extensions::ExtensionViewHost> host =
      kind == AppExtensionViewKind::kPopup
          ? extensions::ExtensionViewHostFactory::CreatePopupHost(*extension,
                                                                  url, browser)
          : extensions::ExtensionViewHostFactory::CreateSidePanelHost(
                *extension, url, browser, nullptr);
  if (!host) {
    return nullptr;
  }
  std::unique_ptr<AppExtensionView> view(new AppExtensionView(
      std::move(host), browser, kind, std::move(resized), std::move(closed)));
  view->BuildWidget(wayland_app_id);
  view->host_->CreateRendererSoon();
  return view;
}

AppExtensionView::AppExtensionView(
    std::unique_ptr<extensions::ExtensionViewHost> host,
    Browser* browser,
    AppExtensionViewKind kind,
    Resized resized,
    base::OnceClosure closed)
    : host_(std::move(host)),
      browser_(browser),
      kind_(kind),
      resized_(std::move(resized)),
      closed_(std::move(closed)) {
  host_->set_view(this);
  Observe(host_->host_contents());
  host_->SetCloseHandler(base::BindOnce(&AppExtensionView::ClosedByChrome,
                                        weak_factory_.GetWeakPtr()));
  browser_observation_.Observe(GlobalBrowserCollection::GetInstance());
  content::BrowserContext* context = host_->browser_context();
  registry_observation_.Observe(extensions::ExtensionRegistry::Get(context));
  hosts_observation_.Observe(extensions::ExtensionHostRegistry::Get(context));
  profile_observation_.Observe(Profile::FromBrowserContext(context));
}

AppExtensionView::~AppExtensionView() {
  weak_factory_.InvalidateWeakPtrs();
  closed_.Reset();
  Observe(nullptr);
  if (web_view_) {
    web_view_->SetWebContents(nullptr);
    web_view_ = nullptr;
  }
  if (widget_) {
    if (IsRunningOnWayland()) {
      DetachWaylandNative(widget_->GetNativeWindow());
    }
    widget_->CloseNow();
    widget_.reset();
  }
  delegate_.reset();
  host_->set_view(nullptr);
}

void AppExtensionView::BuildWidget(const char* wayland_app_id) {
  delegate_ = std::make_unique<views::WidgetDelegate>();
  delegate_->SetFrameViewFactory(base::BindRepeating(
      [](views::Widget* widget) -> std::unique_ptr<views::FrameView> {
        return std::make_unique<views::NativeFrameView>(widget);
      }));
  web_view_ = delegate_->SetContentsView(
      std::make_unique<views::WebView>(host_->browser_context()));
  widget_ = std::make_unique<views::Widget>();
  views::Widget::InitParams params(
      views::Widget::InitParams::CLIENT_OWNS_WIDGET,
      views::Widget::InitParams::TYPE_WINDOW);
  params.delegate = delegate_.get();
  params.bounds = gfx::Rect(gfx::Point(kParkedCoordinate, kParkedCoordinate),
                            kStartingSize);
  params.remove_standard_frame = true;
  params.shadow_type = views::Widget::InitParams::ShadowType::kNone;
  params.opacity = views::Widget::InitParams::WindowOpacity::kOpaque;
  params.name = "ArdiaExtensionView";
  if (wayland_app_id) {
    params.wayland_app_id = wayland_app_id;
  }
  widget_->Init(std::move(params));
  web_view_->SetWebContents(contents());
}

content::WebContents* AppExtensionView::contents() const {
  return host_->host_contents();
}

gfx::NativeWindow AppExtensionView::native_window() const {
  return widget_ ? widget_->GetNativeWindow() : gfx::NativeWindow();
}

void AppExtensionView::ShowInactive() {
  if (widget_ && !widget_->IsVisible()) {
    widget_->ShowInactive();
  }
}

gfx::NativeView AppExtensionView::GetNativeView() {
  return contents()->GetNativeView();
}

void AppExtensionView::ResizeDueToAutoResize(content::WebContents* web_contents,
                                             const gfx::Size& new_size) {
  if (kind_ != AppExtensionViewKind::kPopup || new_size == preferred_size_) {
    return;
  }
  preferred_size_ = new_size;
  if (resized_) {
    resized_.Run(new_size);
  }
}

void AppExtensionView::RenderFrameCreated(
    content::RenderFrameHost* render_frame_host) {
  if (render_frame_host == contents()->GetPrimaryMainFrame()) {
    EnableAutoResize(render_frame_host);
  }
}

bool AppExtensionView::HandleKeyboardEvent(
    content::WebContents* source,
    const input::NativeWebKeyboardEvent& event) {
  return false;
}

void AppExtensionView::OnLoaded() {}

void AppExtensionView::RenderFrameHostChanged(
    content::RenderFrameHost* old_host,
    content::RenderFrameHost* new_host) {
  if (old_host && new_host == contents()->GetPrimaryMainFrame() &&
      new_host->IsRenderFrameLive()) {
    EnableAutoResize(new_host);
  }
}

void AppExtensionView::OnBrowserClosed(BrowserWindowInterface* browser) {
  if (browser != browser_) {
    return;
  }
  browser_ = nullptr;
  CloseNow();
}

void AppExtensionView::OnExtensionUnloaded(
    content::BrowserContext* browser_context,
    const extensions::Extension* extension,
    extensions::UnloadedExtensionReason reason) {
  if (extension->id() == host_->extension_id()) {
    CloseNow();
  }
}

void AppExtensionView::OnShutdown(extensions::ExtensionRegistry* registry) {
  registry_observation_.Reset();
  CloseNow();
}

void AppExtensionView::OnExtensionHostRenderProcessGone(
    content::BrowserContext* browser_context,
    extensions::ExtensionHost* extension_host) {
  if (extension_host == host_.get()) {
    CloseSoon();
  }
}

void AppExtensionView::OnExtensionHostRegistryShutdown(
    extensions::ExtensionHostRegistry* registry) {
  hosts_observation_.Reset();
  CloseNow();
}

void AppExtensionView::OnProfileWillBeDestroyed(Profile* profile) {
  profile_observation_.Reset();
  CloseNow();
}

void AppExtensionView::EnableAutoResize(content::RenderFrameHost* frame) {
  if (kind_ != AppExtensionViewKind::kPopup || !frame->GetView()) {
    return;
  }
  frame->GetView()->EnableAutoResize(kPopupMinimum, kPopupMaximum);
}

void AppExtensionView::ClosedByChrome(extensions::ExtensionHost* host) {
  CloseSoon();
}

void AppExtensionView::CloseSoon() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&AppExtensionView::CloseNow,
                                weak_factory_.GetWeakPtr()));
}

void AppExtensionView::CloseNow() {
  if (closed_) {
    std::move(closed_).Run();
  }
}

}
