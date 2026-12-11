import { AbilityConstant, UIAbility, Want } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
import { appStore } from '../state/AppStore';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    this.handleIncomingWant(want);
  }

  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    this.handleIncomingWant(want);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    appStore.initialize(this.context);
    windowStage.loadContent('pages/Index', () => {});
  }

  onForeground(): void {
    appStore.onScenePhase('active');
  }

  onBackground(): void {
    appStore.onScenePhase('background');
  }

  private handleIncomingWant(want: Want): void {
    const uri = want.uri ?? '';
    if (uri.startsWith('miao://pair')) {
      appStore.handlePairingLink(uri);
    } else if (uri.startsWith('miao://auth')) {
      const idx = uri.indexOf('code=');
      if (idx >= 0) {
        const tail = uri.slice(idx + 5);
        const code = decodeURIComponent(tail.split('&')[0] ?? '');
        if (code.length > 0) {
          appStore.completeOAuthSignIn(code);
        }
      }
    }
  }
}
