import { useId } from 'react';

type LChatMarkProps = {
  className?: string;
  label?: string;
};

type LChatWordmarkProps = {
  className?: string;
  label?: string;
};

/**
 * Pure-vector layered LChat badge icon (no system font dependency).
 * Uses CSS theme tokens so it adapts cleanly across dark/light themes and accent presets.
 */
export function LChatMark({ className = 'size-8 shrink-0', label }: LChatMarkProps) {
  const uid = useId().replace(/:/g, '');
  const bgId = `lchat-bg-${uid}`;
  const rimId = `lchat-rim-${uid}`;
  const decorative = !label;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 512 512"
      className={className}
      role={decorative ? undefined : 'img'}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative ? true : undefined}
    >
      <defs>
        <linearGradient id={bgId} x1="64" y1="32" x2="448" y2="480" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--accent-text)" />
          <stop offset="48%" stopColor="var(--accent)" />
          <stop offset="100%" stopColor="var(--accent-strong)" />
        </linearGradient>
        <linearGradient id={rimId} x1="32" y1="32" x2="480" y2="480" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--text-on-accent)" stopOpacity="0.28" />
          <stop offset="100%" stopColor="var(--text-on-accent)" stopOpacity="0.04" />
        </linearGradient>
      </defs>
      <g id="layer-badge">
        <g id="badge-backplate">
          <path
            d="M 144 32 H 368 A 112 112 0 0 1 480 144 V 368 A 112 112 0 0 1 368 480 H 144 A 112 112 0 0 1 32 368 V 144 A 112 112 0 0 1 144 32 Z"
            fill={`url(#${bgId})`}
          />
          <path
            d="M 144 40 H 368 A 104 104 0 0 1 472 144 V 368 A 104 104 0 0 1 368 472 H 144 A 104 104 0 0 1 40 368 V 144 A 104 104 0 0 1 144 40 Z"
            fill="none"
            stroke={`url(#${rimId})`}
            strokeWidth="4"
          />
        </g>
        <g id="layer-glyph-L">
          <path
            d="M 150 156 A 36 36 0 0 1 222 156 V 292 A 28 28 0 0 0 250 320 H 342 A 36 36 0 0 1 342 392 H 214 A 64 64 0 0 1 150 328 Z"
            fill="var(--text-on-accent)"
          />
        </g>
        <g id="layer-chat-spark">
          <path
            d="M 338 146 A 40 40 0 1 1 338 226 A 40 40 0 1 1 338 146 Z"
            fill="var(--text-on-accent)"
            fillOpacity="0.92"
          />
        </g>
      </g>
    </svg>
  );
}

/**
 * Pure-vector layered LChat horizontal wordmark (badge L + pure-path Chat glyphs).
 * Text glyphs inherit `currentColor` for full contrast on both light and dark surfaces.
 */
export function LChatWordmark({ className = 'h-7 w-auto shrink-0 text-ink', label = 'LChat 标识' }: LChatWordmarkProps) {
  const uid = useId().replace(/:/g, '');
  const bgId = `lchat-wm-${uid}`;
  const decorative = !label;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 536 160"
      className={className}
      role={decorative ? undefined : 'img'}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative ? true : undefined}
    >
      <defs>
        <linearGradient id={bgId} x1="20" y1="12" x2="140" y2="148" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--accent-text)" />
          <stop offset="48%" stopColor="var(--accent)" />
          <stop offset="100%" stopColor="var(--accent-strong)" />
        </linearGradient>
      </defs>
      <g id="layer-badge">
        <g id="badge-backplate">
          <path
            d="M 46 12 H 114 A 34 34 0 0 1 148 46 V 114 A 34 34 0 0 1 114 148 H 46 A 34 34 0 0 1 12 114 V 46 A 34 34 0 0 1 46 12 Z"
            fill={`url(#${bgId})`}
          />
        </g>
        <g id="glyph-L">
          <path
            d="M 47.8 49.6 A 10.9 10.9 0 0 1 69.6 49.6 V 90.9 A 8.5 8.5 0 0 0 78.1 99.4 H 106 A 10.9 10.9 0 0 1 106 121.2 H 67.2 A 19.4 19.4 0 0 1 47.8 101.8 Z"
            fill="var(--text-on-accent)"
          />
        </g>
        <g id="layer-chat-spark">
          <path
            d="M 104.8 46.6 A 12.1 12.1 0 1 1 104.8 70.8 A 12.1 12.1 0 1 1 104.8 46.6 Z"
            fill="var(--text-on-accent)"
            fillOpacity="0.92"
          />
        </g>
      </g>
      <g id="layer-wordmark-chat" fill="currentColor">
        <g id="glyph-C">
          <path d="M 249.2 51.9 A 42 42 0 1 0 249.2 108.1 A 8 8 0 0 0 237.3 97.4 A 26 26 0 1 1 237.3 62.6 A 8 8 0 0 0 249.2 51.9 Z" />
        </g>
        <g id="glyph-h">
          <path d="M 272 46 A 8 8 0 0 1 288 46 V 66.1 A 36 36 0 0 1 344 96 V 114 A 8 8 0 0 1 328 114 V 96 A 20 20 0 0 0 288 96 V 114 A 8 8 0 0 1 272 114 Z" />
        </g>
        <g id="glyph-a">
          <path
            fillRule="evenodd"
            d="M 416 72.7 V 68 A 8 8 0 0 1 432 68 V 114 A 8 8 0 0 1 416 114 V 109.3 A 31 31 0 1 1 416 72.7 Z M 406 91 A 15 15 0 1 0 376 91 A 15 15 0 1 0 406 91 Z"
          />
        </g>
        <g id="glyph-t">
          <path d="M 466 52 A 8 8 0 0 1 482 52 V 62 H 496 A 7 7 0 0 1 496 76 H 482 V 98 A 8 8 0 0 0 490 106 H 500 A 8 8 0 0 1 500 122 H 490 A 24 24 0 0 1 466 98 V 76 H 456 A 7 7 0 0 1 456 62 H 466 Z" />
        </g>
      </g>
    </svg>
  );
}
