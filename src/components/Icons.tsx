import React from 'react';

interface IconProps {
  size?: number;
  className?: string;
  style?: React.CSSProperties;
}

/**
 * Canonical Engram Google AI-Era 2026 borderless emblem (Feathered Calligraphic Quill & Luminous Memory Trace).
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
        <path d="M 41.0 93.0 C 45.0 70.5 62.0 48.0 87.5 35.5 C 96.0 31.2 100.5 36.8 96.2 44.2 C 105.0 35.0 120.5 26.5 135.5 24.8 C 147.5 23.6 155.5 29.8 153.5 40.5 C 151.0 54.5 133.0 72.0 111.5 82.5 C 91.5 92.2 68.5 95.8 48.0 97.4 C 42.0 97.8 40.0 96.2 41.0 93.0 Z"/>
        <path d="M 25.5 150.5 C 20.5 140.5 32.5 122.0 54.5 120.0 C 74.5 118.0 87.0 133.0 106.5 135.0 C 124.5 137.0 138.5 125.5 150.5 114.5 C 158.5 107.5 167.0 115.5 161.5 129.5 C 154.5 148.0 133.5 164.5 107.0 164.5 C 82.0 164.5 69.5 147.5 51.5 147.0 C 40.5 146.7 33.5 158.0 27.8 154.5 C 26.2 153.5 26.5 152.0 25.5 150.5 Z"/>
      </clipPath>
      <linearGradient id="engram-ui-blue" x1="96" y1="104" x2="164" y2="152" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#297CFF"/>
        <stop offset="55%" stopColor="#3187FC"/>
        <stop offset="100%" stopColor="#3E92FF"/>
      </linearGradient>
      <radialGradient id="engram-ui-green" cx="40" cy="142" r="54" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#14B86B" stopOpacity="1"/>
        <stop offset="44%" stopColor="#18B678" stopOpacity="0.96"/>
        <stop offset="72%" stopColor="#1BAEA8" stopOpacity="0.64"/>
        <stop offset="88%" stopColor="#1E9CEB" stopOpacity="0.24"/>
        <stop offset="100%" stopColor="#297CFF" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-red" cx="126" cy="34" r="66" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#F33E3F" stopOpacity="1"/>
        <stop offset="40%" stopColor="#F24344" stopOpacity="0.98"/>
        <stop offset="66%" stopColor="#EB4A5C" stopOpacity="0.72"/>
        <stop offset="85%" stopColor="#7676F6" stopOpacity="0.30"/>
        <stop offset="100%" stopColor="#3187FC" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-gold" cx="94" cy="42" r="26" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#E88A04" stopOpacity="1"/>
        <stop offset="42%" stopColor="#EB7410" stopOpacity="0.94"/>
        <stop offset="70%" stopColor="#F77A16" stopOpacity="0.50"/>
        <stop offset="88%" stopColor="#F47420" stopOpacity="0.12"/>
        <stop offset="100%" stopColor="#F47420" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-lime" cx="44" cy="130" r="26" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#68CE2A" stopOpacity="0.94"/>
        <stop offset="50%" stopColor="#3AC04E" stopOpacity="0.60"/>
        <stop offset="82%" stopColor="#1CB872" stopOpacity="0.14"/>
        <stop offset="100%" stopColor="#1CB872" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-boost" cx="130" cy="134" r="102" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#297CFF" stopOpacity="0.96"/>
        <stop offset="56%" stopColor="#3187FC" stopOpacity="0.48"/>
        <stop offset="100%" stopColor="#3187FC" stopOpacity="0"/>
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
