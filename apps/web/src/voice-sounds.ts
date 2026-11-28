const tones = {
  join: [440, 660],
  leave: [660, 440],
  mute: [390],
  unmute: [550],
} as const;

export function createVoiceSounds() {
  let context: AudioContext | undefined;
  return {
    prepare() {
      if (typeof AudioContext === "undefined") return;
      try {
        context ??= new AudioContext();
        if (context.state === "suspended") void context.resume().catch(() => {});
      } catch {
        // Audio cues are optional when the browser cannot start audio.
      }
    },
    play(cue: keyof typeof tones) {
      if (!context || context.state !== "running") return;
      const output = context;
      tones[cue].forEach((frequency, index) => {
        const start = output.currentTime + index * 0.085;
        const oscillator = output.createOscillator();
        const gain = output.createGain();
        oscillator.frequency.value = frequency;
        gain.gain.setValueAtTime(0, start);
        gain.gain.linearRampToValueAtTime(0.045, start + 0.015);
        gain.gain.linearRampToValueAtTime(0, start + 0.075);
        oscillator.connect(gain).connect(output.destination);
        oscillator.start(start);
        oscillator.stop(start + 0.08);
      });
    },
    dispose() {
      if (context && context.state !== "closed") void context.close().catch(() => {});
      context = undefined;
    },
  };
}
