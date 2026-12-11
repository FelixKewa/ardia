#ifndef ARDIA_LINUX_AC_LINUX_APP_EXTENSION_VIEW_H_
#define ARDIA_LINUX_AC_LINUX_APP_EXTENSION_VIEW_H_

#include <memory>
#include <string>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "chrome/browser/extensions/extension_view.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "content/public/browser/web_contents_observer.h"
#include "extensions/browser/extension_host_registry.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_registry_observer.h"
#include "ui/gfx/geometry/size.h"
#include "ui/gfx/native_ui_types.h"

class Browser;
class GURL;
class Profile;

namespace extensions {
class ExtensionViewHost;
}

namespace views {
class WebView;
class Widget;
class WidgetDelegate;
}

namespace ardiacore::linux_app {

enum class AppExtensionViewKind { kPopup, kSidePanel };

class AppExtensionView : public extensions::ExtensionView,
                         public content::WebContentsObserver,
                         public BrowserCollectionObserver,
                         public extensions::ExtensionRegistryObserver,
                         public extensions::ExtensionHostRegistry::Observer,
                         public ProfileObserver {
 public:
  using Resized = base::RepeatingCallback<void(const gfx::Size&)>;

  static std::unique_ptr<AppExtensionView> Open(Browser* browser,
                                                const GURL& url,
                                                AppExtensionViewKind kind,
                                                const char* wayland_app_id,
                                                Resized resized,
                                                base::OnceClosure closed);

  AppExtensionView(const AppExtensionView&) = delete;
  AppExtensionView& operator=(const AppExtensionView&) = delete;
  ~AppExtensionView() override;

  content::WebContents* contents() const;
  gfx::NativeWindow native_window() const;
  void ShowInactive();

  gfx::NativeView GetNativeView() override;
  void ResizeDueToAutoResize(content::WebContents* web_contents,
                             const gfx::Size& new_size) override;
  void RenderFrameCreated(content::RenderFrameHost* render_frame_host) override;
  bool HandleKeyboardEvent(content::WebContents* source,
                           const input::NativeWebKeyboardEvent& event) override;
  void OnLoaded() override;

  void RenderFrameHostChanged(content::RenderFrameHost* old_host,
                              content::RenderFrameHost* new_host) override;

  void OnBrowserClosed(BrowserWindowInterface* browser) override;

  void OnExtensionUnloaded(content::BrowserContext* browser_context,
                           const extensions::Extension* extension,
                           extensions::UnloadedExtensionReason reason) override;
  void OnShutdown(extensions::ExtensionRegistry* registry) override;

  void OnExtensionHostRenderProcessGone(
      content::BrowserContext* browser_context,
      extensions::ExtensionHost* extension_host) override;
  void OnExtensionHostRegistryShutdown(
      extensions::ExtensionHostRegistry* registry) override;

  void OnProfileWillBeDestroyed(Profile* profile) override;

 private:
  AppExtensionView(std::unique_ptr<extensions::ExtensionViewHost> host,
                   Browser* browser,
                   AppExtensionViewKind kind,
                   Resized resized,
                   base::OnceClosure closed);

  void BuildWidget(const char* wayland_app_id);
  void EnableAutoResize(content::RenderFrameHost* frame);
  void ClosedByChrome(extensions::ExtensionHost* host);
  void CloseSoon();
  void CloseNow();

  std::unique_ptr<extensions::ExtensionViewHost> host_;
  raw_ptr<Browser> browser_;
  const AppExtensionViewKind kind_;
  Resized resized_;
  base::OnceClosure closed_;
  gfx::Size preferred_size_;
  std::unique_ptr<views::WidgetDelegate> delegate_;
  std::unique_ptr<views::Widget> widget_;
  raw_ptr<views::WebView> web_view_ = nullptr;
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver>
      browser_observation_{this};
  base::ScopedObservation<extensions::ExtensionRegistry,
                          extensions::ExtensionRegistryObserver>
      registry_observation_{this};
  base::ScopedObservation<extensions::ExtensionHostRegistry,
                          extensions::ExtensionHostRegistry::Observer>
      hosts_observation_{this};
  base::ScopedObservation<Profile, ProfileObserver> profile_observation_{this};
  base::WeakPtrFactory<AppExtensionView> weak_factory_{this};
};

}

#endif
