import { useSettings } from "@/store/settings";

const FILL_TONE_HZ = 880;
const FILL_VOLUME = 0.08;
// exponential ramps can't reach 0
const SILENT_GAIN = 0.0001;
const FILL_DURATION_S = 0.12;

let ctx: AudioContext | undefined;

/** Short WebAudio blip on a fill (ticket + position close), when Settings → Fill sound is on. No asset files. */
export function playFill() {
  if (!useSettings.getState().fillSound) return;
  try {
    ctx ??= new AudioContext();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    const end = ctx.currentTime + FILL_DURATION_S;
    osc.frequency.value = FILL_TONE_HZ;
    gain.gain.setValueAtTime(FILL_VOLUME, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(SILENT_GAIN, end);
    osc.connect(gain).connect(ctx.destination);
    osc.start();
    osc.stop(end);
  } catch {
    // no audio device: silent
  }
}
