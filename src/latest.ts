/**
 * "Last request wins" per key. Call `begin(key)` before an async request and
 * keep the returned sequence number; after the `await`, apply the result only
 * if `isCurrent(key, seq)` — any newer `begin` for the same key invalidates it.
 */
export interface LatestGate {
  begin(key: string): number;
  isCurrent(key: string, seq: number): boolean;
}

/**
 * Pure. One call of `work` at a time, and of those that wait only the last:
 * what was asked for last is what is done last. One that was passed over ends
 * without an error.
 */
export function createLastOnly<T>(work: (x: T) => Promise<unknown>): (x: T) => Promise<void> {
  interface Job { x: T; ok: () => void; fail: (e: unknown) => void }
  let running = false;
  let next: Job | null = null;
  const run = (job: Job) => {
    running = true;
    work(job.x).then(job.ok, job.fail).finally(() => {
      running = false;
      const waits = next;
      next = null;
      if (waits) run(waits);
    });
  };
  return (x) => new Promise<void>((ok, fail) => {
    const job = { x, ok: () => ok(), fail };
    if (!running) { run(job); return; }
    next?.ok();
    next = job;
  });
}

export function createLatestGate(): LatestGate {
  const seqs = new Map<string, number>();
  return {
    begin(key) {
      const seq = (seqs.get(key) ?? 0) + 1;
      seqs.set(key, seq);
      return seq;
    },
    isCurrent(key, seq) {
      return seqs.get(key) === seq;
    },
  };
}
