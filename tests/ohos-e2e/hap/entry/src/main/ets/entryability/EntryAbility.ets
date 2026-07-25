import UIAbility from '@ohos.app.ability.UIAbility';
import * as anyconnectE2e from 'libentry.so';

export default class EntryAbility extends UIAbility {
  onCreate(): void {
    const result: number = anyconnectE2e.run();
    console.info(`ANYCONNECT_RS_E2E_RESULT=${result}`);
  }
}
