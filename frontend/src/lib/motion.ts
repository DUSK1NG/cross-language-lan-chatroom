import { useEffect, useState } from 'react';

const REDUCED_MOTION_QUERY = '(prefers-reduced-motion: reduce)';

/** True when the OS requests reduced motion. */
export function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia(REDUCED_MOTION_QUERY).matches;
}

/** Motion gate shared by CSS and Framer Motion for the performance profile and OS preference. */
export function effectsDisabled(): boolean {
  return (typeof document !== 'undefined' && document.documentElement.dataset.effects === 'off')
    || prefersReducedMotion();
}

/** Spec easing and durations, in seconds for Framer Motion. */
export const ease = [0.22, 1, 0.36, 1] as const;
export const easeExit = [0.45, 0, 0.8, 0.55] as const;
export const duration = { surface: 0.15, open: 0.25, exit: 0.12 } as const;

/** Duration multiplier published by the native performance profile. */
let motionScale = 1;
export function setMotionScale(scale: number | undefined) {
  motionScale = typeof scale === 'number' && Number.isFinite(scale) ? Math.min(2, Math.max(0.25, scale)) : 1;
  if (typeof document !== 'undefined') document.documentElement.style.setProperty('--motion-scale', String(motionScale));
}
export function scaled(seconds: number) {
  return effectsDisabled() ? 0 : seconds * motionScale;
}

/** Reactively tracks OS prefers-reduced-motion changes. */
export function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(prefersReducedMotion);
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return undefined;
    const media = window.matchMedia(REDUCED_MOTION_QUERY);
    const update = () => setReduced(media.matches);
    update();
    media.addEventListener?.('change', update);
    return () => media.removeEventListener?.('change', update);
  }, []);
  return reduced;
}

/** Re-render when the effects gate or OS reduced-motion setting flips so MotionConfig follows it. */
export function useEffectsDisabled(): boolean {
  const reduced = usePrefersReducedMotion();
  const [off, setOff] = useState(effectsDisabled);
  useEffect(() => {
    setOff(effectsDisabled());
    const observer = new MutationObserver(() => setOff(effectsDisabled()));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-effects'] });
    return () => observer.disconnect();
  }, [reduced]);
  return off || reduced;
}
