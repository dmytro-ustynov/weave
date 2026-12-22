/** The Weave mark: two gradient strands forming a W, crossed by one thread.
 *  The thread takes the text colour, so it works on light and dark themes.
 *  Same drawing as assets/brand/weave-mark.svg. */
export function LogoMark({ height = 20 }: { height?: number }) {
  return (
    <svg
      className="logo-mark"
      width={height * 1.5}
      height={height}
      viewBox="0 0 300 200"
      aria-hidden="true"
      fill="none"
      strokeLinecap="round"
    >
      <defs>
        <linearGradient id="weave-mark-g" gradientUnits="userSpaceOnUse" x1="10" y1="0" x2="290" y2="0">
          <stop offset="0" stopColor="#7C9CFF" />
          <stop offset="1" stopColor="#C084FC" />
        </linearGradient>
      </defs>
      <path d="M20 40 C 60 40, 70 170, 110 170 S 150 40, 150 40" stroke="url(#weave-mark-g)" strokeWidth="16" />
      <path d="M150 40 C 150 40, 190 170, 190 170 S 240 40, 280 40" stroke="url(#weave-mark-g)" strokeWidth="16" />
      <path d="M10 110 C 80 60, 220 160, 290 110" stroke="currentColor" strokeWidth="10" />
    </svg>
  );
}

/** Mark plus the word "Weave", for the sidebar and the sign-in box. */
export function Brand() {
  return (
    <div className="brand">
      <LogoMark />
      <span>Weave</span>
    </div>
  );
}
