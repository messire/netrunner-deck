/**
 * One creation at a time in each space: a double
 * click on "+" makes one session, not two. Pure, covered by `once.test.ts`.
 */

/** So long after a creation the same click may still be a double click. */
export const DOUBLE_MS = 500;

/**
 * Runs `work` unless one for the same `key` is under way or has just
 * succeeded; then nothing runs and the result is `undefined`. After a failure
 * it can be tried again at once.
 */
export function createOnce() {
  const busy = new Set<string>();
  return async <T>(key: string, work: () => Promise<T>): Promise<T | undefined> => {
    if (busy.has(key)) return undefined;
    busy.add(key);
    try {
      const made = await work();
      setTimeout(() => busy.delete(key), DOUBLE_MS);
      return made;
    } catch (e) {
      busy.delete(key);
      throw e;
    }
  };
}
