import { UIAbility } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';

export default class EntryAbility extends UIAbility {
  onWindowStageCreate(stage: window.WindowStage): void {
    try {
      stage.loadContent('pages/Index').catch(() => console.error('Page load failed'));
    } catch {
      console.error('Window setup failed');
    }
    stage.getMainWindow().then((win: window.Window) => {
      win.setWindowSystemBarEnable([]).catch(() => {});
    }).catch(() => {});
  }
}

