interface Window {
  count: number;
  endsAt: number;
}

/** Counts attempts per key in fixed windows. AUTH runs as one process, so memory is enough. */
export class AttemptLimit {
  readonly #windows = new Map<string, Window>();

  constructor(
    private readonly duration: number,
    private readonly maxKeys = 10_000,
  ) {}

  /** Counts one attempt for every key, or none when any of them has reached its limit. */
  take(limits: Record<string, number>, now = Date.now()): boolean {
    const keys = Object.entries(limits);
    if (keys.some(([key, limit]) => this.#count(key, now) >= limit)) return false;
    for (const [key] of keys) {
      const count = this.#count(key, now);
      if (count === 0) this.#open(key, now);
      this.#windows.get(key)!.count = count + 1;
    }
    return true;
  }

  forget(keys: string[]) {
    for (const key of keys) this.#windows.delete(key);
  }

  #count(key: string, now: number) {
    const window = this.#windows.get(key);
    return window && window.endsAt > now ? window.count : 0;
  }

  #open(key: string, now: number) {
    // Every window has the same length, so the first ones in the map end first.
    this.#windows.delete(key);
    for (const [other, { endsAt }] of this.#windows) {
      if (endsAt > now && this.#windows.size < this.maxKeys) break;
      this.#windows.delete(other);
    }
    this.#windows.set(key, { count: 0, endsAt: now + this.duration });
  }
}
