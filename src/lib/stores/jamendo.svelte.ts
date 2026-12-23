/** Whether Jamendo can be used, which takes a client ID of the listener's own.
 *
 *  The ID is not here and cannot be: it goes to Rust once, when it is entered,
 *  and no command gives it back. */

import { ipc, IpcUnavailableError } from '../ipc';

class JamendoState {
  hasId = $state(false);
  /** What was wrong with the ID last, or how long Jamendo is being left alone. */
  problem = $state<string | null>(null);

  async refresh() {
    try {
      const status = await ipc.jamendoStatus();
      this.hasId = status.has_id;
      this.problem = status.problem;
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) console.error('jamendo_status failed', e);
    }
  }

  /** Use another ID, or none. Rejects with the reason when it is refused, and
   *  then whatever was there before is still in use. */
  async setId(id: string | null) {
    try {
      await ipc.jamendoSetId(id);
    } finally {
      await this.refresh();
    }
  }
}

export const jamendo = new JamendoState();
