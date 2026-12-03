import { useEffect, useState } from 'react';

/**
 * Whole seconds left until a deadline the host reported as "N seconds from now". The countdown
 * restarts from the new figure whenever the host reports a different one or the key changes,
 * and ticks locally once a second in between.
 */
export function useCountdown(seconds: number, resetKey: string): number {
  const [deadline, setDeadline] = useState(() => Date.now() + seconds * 1000);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    const current = Date.now();
    setDeadline(current + seconds * 1000);
    setNow(current);
  }, [seconds, resetKey]);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  return Math.max(0, Math.ceil((deadline - now) / 1000));
}
