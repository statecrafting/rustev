// Forced garbage collection for the tests of Promises a host drops (spec 063
// 3.4.5). The flag is set here, so `node --test` needs no argument.
import { setFlagsFromString } from 'node:v8';
import { runInNewContext } from 'node:vm';

setFlagsFromString('--expose-gc');
const gc = runInNewContext('gc');

/** Collect garbage over several event-loop turns: a collected Promise is
 * reported to the binding by a finalizer, which runs in a later turn. */
export async function collect() {
  for (let i = 0; i < 20; i++) {
    gc();
    await new Promise((r) => setImmediate(r));
  }
}
