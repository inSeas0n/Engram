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
        <path d="M 44.8 116.2 C 65.0 112.8 87.6 103.9 109.3 93.6 C 140.8 78.8 167.4 57.1 180.2 29.5 C 184.8 19.7 185.1 12.1 180.5 9.5 C 175.3 6.6 159.0 11.8 140.8 20.7 C 111.8 34.5 87.6 53.2 74.8 72.4 C 71.4 77.5 66.6 74.9 66.0 68.9 C 59.6 80.3 54.6 91.6 51.2 101.0 C 48.2 108.8 46.6 113.3 44.8 116.2 Z"/>
        <path d="M 11.8 162.5 C 35.4 134.0 69.9 133.5 102.9 147.7 C 128.5 158.9 151.7 157.1 172.3 138.4 C 180.2 131.3 187.1 139.9 180.2 150.7 C 158.5 184.2 122.1 189.6 85.2 172.9 C 59.1 161.0 38.4 163.5 23.1 175.3 C 14.2 181.9 5.9 169.9 11.8 162.5 Z"/>
      </clipPath>
      <linearGradient id="engram-ui-blue" x1="92" y1="108" x2="182" y2="172" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#2980FF"/>
        <stop offset="50%" stopColor="#338FFF"/>
        <stop offset="100%" stopColor="#42A5FF"/>
      </linearGradient>
      <radialGradient id="engram-ui-green" cx="20" cy="162" r="88" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#17C376" stopOpacity="1"/>
        <stop offset="38%" stopColor="#1AC284" stopOpacity="0.98"/>
        <stop offset="60%" stopColor="#1FBCA8" stopOpacity="0.80"/>
        <stop offset="78%" stopColor="#22B0DA" stopOpacity="0.44"/>
        <stop offset="91%" stopColor="#289BF4" stopOpacity="0.14"/>
        <stop offset="100%" stopColor="#2980FF" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-red" cx="158" cy="6" r="96" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FA4D40" stopOpacity="1"/>
        <stop offset="38%" stopColor="#F8544E" stopOpacity="0.97"/>
        <stop offset="60%" stopColor="#EB5776" stopOpacity="0.78"/>
        <stop offset="78%" stopColor="#9A72EC" stopOpacity="0.42"/>
        <stop offset="91%" stopColor="#5882FC" stopOpacity="0.14"/>
        <stop offset="100%" stopColor="#338FFF" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-lime" cx="42" cy="116" r="52" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#69C82E" stopOpacity="1"/>
        <stop offset="44%" stopColor="#4BC342" stopOpacity="0.96"/>
        <stop offset="68%" stopColor="#28BE62" stopOpacity="0.68"/>
        <stop offset="86%" stopColor="#19BE78" stopOpacity="0.26"/>
        <stop offset="100%" stopColor="#17C376" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-gold" cx="124" cy="24" r="36" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#F4AE10" stopOpacity="1"/>
        <stop offset="38%" stopColor="#F39A16" stopOpacity="0.94"/>
        <stop offset="64%" stopColor="#F37E20" stopOpacity="0.60"/>
        <stop offset="84%" stopColor="#F5622E" stopOpacity="0.22"/>
        <stop offset="100%" stopColor="#FA4D40" stopOpacity="0"/>
      </radialGradient>
      <radialGradient id="engram-ui-boost" cx="146" cy="144" r="108" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#2980FF" stopOpacity="0.95"/>
        <stop offset="38%" stopColor="#2F88FF" stopOpacity="0.72"/>
        <stop offset="70%" stopColor="#338FFF" stopOpacity="0.30"/>
        <stop offset="100%" stopColor="#338FFF" stopOpacity="0"/>
      </radialGradient>
    </defs>
    <g clipPath="url(#engram-ui-clip)">
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-blue)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-green)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-red)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-lime)"/>
      <rect x="0" y="0" width="192" height="192" fill="url(#engram-ui-gold)"/>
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
