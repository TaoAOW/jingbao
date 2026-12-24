import { webview } from '@kit.ArkWeb';

@Entry
@Component
struct Index {
  private controller: webview.WebviewController = new webview.WebviewController();

  onPageHide(): void {
    this.controller.runJavaScript('window.dispatchEvent(new Event("pagehide"))').catch(() => {});
  }

  onBackPress(): boolean {
    this.controller.runJavaScript('window.phoneBack && window.phoneBack()').catch(() => {});
    return true;
  }

  build() {
    Column() {
      Web({ src: $rawfile('index.html'), controller: this.controller })
        .javaScriptAccess(true)
        .domStorageAccess(true)
        .databaseAccess(true)
        .fileAccess(false)
        .zoomAccess(false)
        .width('100%')
        .height('100%')
    }.width('100%').height('100%').backgroundColor('#223446')
  }
}
