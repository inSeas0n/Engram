import React from 'react';

interface IconProps {
  size?: number;
  className?: string;
  style?: React.CSSProperties;
}

/**
 * Canonical Engram Google AI-Era 2026 borderless emblem (Calligraphic Quill & Engram Wave).
 * Uses unique `engram-ui-*` gradient IDs to stay collision-free inside the app DOM.
 */
export const EngramMark: React.FC<{ size?: number; className?: string }> = ({
  size = 18,
  className,
}) => (
  <svg
    xmlns="http://www.w3.org/2000/svg"
    viewBox="0 0 192 192"
    width={size}
    height={size}
    className={className}
    aria-hidden="true"
  >
    <defs>
      <clipPath id="engram-ui-clip">
        <path d="M 138.0 23.0 C 149.0 29.0 144.0 57.0 121.0 81.0 C 100.0 102.5 77.0 109.5 60.0 105.5 C 51.5 103.5 52.5 93.0 61.5 80.5 C 77.0 59.0 98.0 39.5 119.0 26.5 C 127.5 21.0 133.5 20.5 138.0 23.0 Z"/>
        <path d="M 25.4 147.7 C 27.6 146.5 34.4 142.3 38.7 140.7 C 43.0 139.1 47.2 138.6 51.1 138.3 C 55.0 138.1 58.7 138.5 62.1 139.1 C 65.4 139.7 68.5 140.8 71.4 141.9 C 74.4 143.0 76.8 144.2 79.8 145.9 C 82.8 147.7 85.6 150.1 89.6 152.2 C 93.5 154.4 98.6 157.3 103.6 158.8 C 108.6 160.2 114.4 160.9 119.5 160.7 C 124.7 160.5 129.9 159.3 134.5 157.6 C 139.1 155.8 143.4 153.1 147.3 150.2 C 151.1 147.2 154.5 143.5 157.5 139.8 C 160.6 136.0 164.2 129.6 165.6 127.5 C 168.7 124.3 165.5 121.2 162.4 124.5 C 160.4 125.7 154.4 129.9 150.5 131.5 C 146.7 133.1 142.7 133.7 139.2 134.0 C 135.7 134.4 132.4 133.9 129.6 133.4 C 126.7 132.8 124.3 131.8 122.0 130.8 C 119.6 129.8 118.0 128.8 115.4 127.3 C 112.9 125.8 110.3 123.8 106.7 121.7 C 103.1 119.7 98.7 116.6 93.7 114.9 C 88.8 113.3 82.5 111.9 76.9 111.7 C 71.3 111.6 65.5 112.4 60.2 113.9 C 55.0 115.4 49.8 117.8 45.2 120.8 C 40.6 123.7 36.5 127.4 32.7 131.3 C 29.0 135.3 24.3 142.1 22.6 144.3 C 19.2 147.0 22.0 150.5 25.4 147.7 Z"/>
      </clipPath>
      <linearGradient id="engram-ui-blue" x1="92" y1="102" x2="166" y2="154" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#267BFF"/>
        <stop offset="52%" stopColor="#3087FD"/>
        <stop offset="100%" stopColor="#3C91FF"/>
      </linearGradient>
      <radialGradient id="engram-ui-green" cx="44.0" cy="130.0" r="52.0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#14BA6D" stopOpacity="1"/>
        <stop offset="42%" stopColor="#19B87A" stopOpacity="0.96"/>
        <stop offset="70%" stopColor="#1DAFA9" stopOpacity="0.64"/>
        <stop offset="88%" stopColor="#209CEB" stopOpacity="0.24"/>
        <stop offset="100%" stopColor="#267BFF" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-red" cx="132.0" cy="30.0" r="56.0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#F34041" stopOpacity="1"/>
        <stop offset="38%" stopColor="#F14649" stopOpacity="0.98"/>
        <stop offset="65%" stopColor="#E94E62" stopOpacity="0.72"/>
        <stop offset="85%" stopColor="#7D78F2" stopOpacity="0.30"/>
        <stop offset="100%" stopColor="#3087FD" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-gold" cx="96.0" cy="46.0" r="22.0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#F29806" stopOpacity="1"/>
        <stop offset="40%" stopColor="#F27E10" stopOpacity="0.94"/>
        <stop offset="70%" stopColor="#F67618" stopOpacity="0.48"/>
        <stop offset="88%" stopColor="#F47220" stopOpacity="0.12"/>
        <stop offset="100%" stopColor="#F47220" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-lime" cx="64.0" cy="82.0" r="24.0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#66CE2A" stopOpacity="0.94"/>
        <stop offset="48%" stopColor="#36BE4E" stopOpacity="0.58"/>
        <stop offset="82%" stopColor="#1AB772" stopOpacity="0.14"/>
        <stop offset="100%" stopColor="#1AB772" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-boost" cx="124.0" cy="140.0" r="106.0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#287DFF" stopOpacity="0.96"/>
        <stop offset="56%" stopColor="#3188FD" stopOpacity="0.48"/>
        <stop offset="100%" stopColor="#3188FD" stopOpacity="0"/>
      </radialGradient>
    </defs>
    <g clipPath="url(#engram-ui-clip)">
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-blue)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-green)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-red)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-gold)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-lime)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-boost)"/>
    </g>
  </svg>
);

const BaseIcon: React.FC<IconProps & { children: React.ReactNode }> = ({
  size = 15,
  className,
  style,
  children,
}) => (
  <svg
    viewBox="0 0 24 24"
    width={size}
    height={size}
    fill="none"
    stroke="currentColor"
    strokeWidth={1.9}
    strokeLinecap="round"
    strokeLinejoin="round"
    className={className}
    style={style}
    aria-hidden="true"
  >
    {children}
  </svg>
);

export const MsExpandMore: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M6.5 9.5 12 15l5.5-5.5" />
  </BaseIcon>
);

export const MsPushPin: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M12 17v5" />
    <path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a1 1 0 0 0 0-2H8a1 1 0 0 0 0 2h1z" />
  </BaseIcon>
);

export const MsAdd: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M12 5v14M5 12h14" />
  </BaseIcon>
);

export const MsClose: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M18 6 6 18M6 6l12 12" />
  </BaseIcon>
);

export const MsSearch: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <circle cx="11" cy="11" r="7" />
    <path d="m20 20-3.8-3.8" />
  </BaseIcon>
);

export const MsCheck: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M5 12.5 9.5 17 19 7.5" />
  </BaseIcon>
);

export const MsAutoAwesome: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M12 3c.5 4.2 3.8 7.5 8 8-4.2.5-7.5 3.8-8 8-.5-4.2-3.8-7.5-8-8 4.2-.5 7.5-3.8 8-8Z" />
  </BaseIcon>
);

export const MsChecklist: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M4.5 7.5 6.5 9.5 10 6" />
    <path d="M13 8h6.5" />
    <path d="M4.5 15.5 6.5 17.5 10 14" />
    <path d="M13 16h6.5" />
  </BaseIcon>
);

export const MsLink: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M10 13a4.5 4.5 0 0 0 6.36.36l2.5-2.5a4.5 4.5 0 0 0-6.36-6.36l-1.3 1.3" />
    <path d="M14 11a4.5 4.5 0 0 0-6.36-.36l-2.5 2.5a4.5 4.5 0 0 0 6.36 6.36l1.3-1.3" />
  </BaseIcon>
);

export const MsCleanup: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M5 19h14" />
    <path d="M8.5 19 10 11h4l1.5 8" />
    <path d="M12 4v7" />
  </BaseIcon>
);

export const MsTitle: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M5 6h14" />
    <path d="M12 6v13" />
  </BaseIcon>
);

export const MsDelete: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M4 7h16" />
    <path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
    <path d="M6.5 7l.8 11.2A1.8 1.8 0 0 0 9.1 20h5.8a1.8 1.8 0 0 0 1.8-1.8L17.5 7" />
  </BaseIcon>
);

export const MsLightMode: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <circle cx="12" cy="12" r="4" />
    <path d="M12 3v2M12 19v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M3 12h2M19 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
  </BaseIcon>
);

export const MsDarkMode: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5Z" />
  </BaseIcon>
);

export const MsAutoMode: React.FC<IconProps> = (p) => (
  <BaseIcon {...p}>
    <circle cx="12" cy="12" r="8" />
    <path d="M12 4v16" />
    <path d="M12 8.5 16.5 13M12 13 15.5 16.5" />
  </BaseIcon>
);
