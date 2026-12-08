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
          <path d="M 156.0 24.0 C 164.0 30.0 154.0 52.0 128.0 76.0 C 102.0 100.0 68.0 112.0 46.0 114.0 C 42.0 114.5 41.5 110.0 45.0 104.5 C 58.0 84.0 82.0 62.0 110.0 40.0 C 128.0 25.5 147.0 18.0 156.0 24.0 Z"/>
          <path d="M 27.0 151.0 C 23.0 138.0 40.0 123.5 67.0 125.5 C 89.5 127.5 103.5 141.5 125.0 137.5 C 141.0 134.5 152.5 123.5 162.5 128.0 C 170.5 131.5 170.0 148.5 156.5 159.5 C 138.0 173.5 109.5 172.0 85.5 160.5 C 65.5 151.0 50.0 153.5 37.5 160.5 C 31.5 163.5 29.0 157.5 27.0 151.0 Z"/>
        </clipPath>
        <linearGradient id="engram-ui-blue" x1="96" y1="104" x2="164" y2="152" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#297CFF"/>
          <stop offset="55%" stopColor="#3187FC"/>
          <stop offset="100%" stopColor="#3E92FF"/>
        </linearGradient>
        <radialGradient id="engram-ui-green" cx="58.0" cy="96.0" r="52.0" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#14B86B" stopOpacity="1"/>
          <stop offset="44%" stopColor="#18B678" stopOpacity="0.96"/>
          <stop offset="72%" stopColor="#1BAEA8" stopOpacity="0.64"/>
          <stop offset="88%" stopColor="#1E9CEB" stopOpacity="0.24"/>
          <stop offset="100%" stopColor="#297CFF" stopOpacity="0"/>
        </radialGradient>
        <radialGradient id="engram-ui-red" cx="144.0" cy="28.0" r="56.0" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#F33E3F" stopOpacity="1"/>
          <stop offset="40%" stopColor="#F24344" stopOpacity="0.98"/>
          <stop offset="66%" stopColor="#EB4A5C" stopOpacity="0.72"/>
          <stop offset="85%" stopColor="#7676F6" stopOpacity="0.30"/>
          <stop offset="100%" stopColor="#3187FC" stopOpacity="0"/>
        </radialGradient>
        <radialGradient id="engram-ui-gold" cx="104.0" cy="40.0" r="30.0" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#E88A04" stopOpacity="1"/>
          <stop offset="42%" stopColor="#EB7410" stopOpacity="0.94"/>
          <stop offset="70%" stopColor="#F77A16" stopOpacity="0.50"/>
          <stop offset="88%" stopColor="#F47420" stopOpacity="0.12"/>
          <stop offset="100%" stopColor="#F47420" stopOpacity="0"/>
        </radialGradient>
        <radialGradient id="engram-ui-lime" cx="76.0" cy="68.0" r="30.0" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#68CE2A" stopOpacity="0.94"/>
          <stop offset="50%" stopColor="#3AC04E" stopOpacity="0.60"/>
          <stop offset="82%" stopColor="#1CB872" stopOpacity="0.14"/>
          <stop offset="100%" stopColor="#1CB872" stopOpacity="0"/>
        </radialGradient>
        <radialGradient id="engram-ui-boost" cx="124.0" cy="146.0" r="98.0" gradientUnits="userSpaceOnUse">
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
