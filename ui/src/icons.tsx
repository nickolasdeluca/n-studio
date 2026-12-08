// Object icons: our own small set, one per kind, following IBExpert's icon
// grammar (a distinct glyph and color per object type) without its artwork.
import type { ReactNode } from "react";

interface IconProps {
  className?: string;
  size?: number;
}

function Svg({ children, className, size = 14 }: IconProps & { children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.3}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden
    >
      {children}
    </svg>
  );
}

const glyphs: Record<string, ReactNode> = {
  database: (
    <>
      <ellipse cx="8" cy="3.8" rx="5" ry="1.9" />
      <path d="M3 3.8v8.4c0 1 2.2 1.9 5 1.9s5-.9 5-1.9V3.8M3 8c0 1 2.2 1.9 5 1.9s5-.9 5-1.9" />
    </>
  ),
  domain: <path d="M8 2.2 13 5v6L8 13.8 3 11V5zM3 5l5 2.8L13 5M8 7.8v6" />,
  // A sigma: the summary row
  sum: <path d="M12 3.5V3H4l4.5 5L4 13h8v-.5" />,
  table: (
    <>
      <rect x="2.2" y="3" width="11.6" height="10" rx="1" />
      <path d="M2.2 6.3h11.6M2.2 9.6h11.6M6.3 6.3V13" />
    </>
  ),
  view: (
    <>
      <path d="M1.8 8s2.3-4.2 6.2-4.2S14.2 8 14.2 8s-2.3 4.2-6.2 4.2S1.8 8 1.8 8z" />
      <circle cx="8" cy="8" r="1.9" />
    </>
  ),
  procedure: (
    <>
      <rect x="2.2" y="2.2" width="11.6" height="11.6" rx="1.5" />
      <path d="m5.2 6 2 2-2 2M8.6 10.6h2.4" />
    </>
  ),
  function: <path d="M10.8 2.6c-1.6-.4-2.7.3-3 1.9L6.4 11.6c-.3 1.6-1.4 2.2-3 1.8M4.6 6.4h5.6" />,
  package: (
    <>
      <path d="M2.4 4.6 8 2l5.6 2.6v6.8L8 14l-5.6-2.6z" />
      <path d="M2.4 4.6 8 7.2l5.6-2.6M8 7.2V14M5.2 3.3l5.6 2.6" />
    </>
  ),
  trigger: <path d="M9 1.8 3.6 9h4l-1 5.2L12.4 7h-4z" />,
  generator: (
    <>
      <path d="M3 5.4h10M3 10.6h10M6.2 2.6 5.2 13.4M10.8 2.6l-1 10.8" />
    </>
  ),
  exception: (
    <>
      <path d="M8 2.2 14 13H2z" />
      <path d="M8 6.6v3M8 11.3v.1" />
    </>
  ),
  udf: (
    <>
      <path d="M6 2.6H4.4c-.8 0-1.2.4-1.2 1.2v2.6L2 8l1.2 1.6v2.6c0 .8.4 1.2 1.2 1.2H6M10 2.6h1.6c.8 0 1.2.4 1.2 1.2v2.6L14 8l-1.2 1.6v2.6c0 .8-.4 1.2-1.2 1.2H10" />
    </>
  ),
  role: (
    <>
      <circle cx="8" cy="5.4" r="2.6" />
      <path d="M3 13.6c.5-2.6 2.5-4 5-4s4.5 1.4 5 4" />
    </>
  ),
  index: (
    <>
      <path d="M3 3.4h6.4M3 6.4h4.4M3 9.4h6.4M3 12.4h3.4" />
      <path d="M12 3v10M10.2 11.2 12 13l1.8-1.8" />
    </>
  ),
  // PostgreSQL's kinds
  schema: (
    <>
      <rect x="2.2" y="2.2" width="5" height="5" rx="1" />
      <rect x="8.8" y="2.2" width="5" height="5" rx="1" />
      <rect x="2.2" y="8.8" width="5" height="5" rx="1" />
      <rect x="8.8" y="8.8" width="5" height="5" rx="1" />
    </>
  ),
  materialized_view: (
    <>
      <path d="M1.8 7s2.3-4.2 6.2-4.2S14.2 7 14.2 7s-2.3 4.2-6.2 4.2S1.8 7 1.8 7z" />
      <circle cx="8" cy="7" r="1.7" />
      <path d="M3 13.6h10" />
    </>
  ),
  sequence: (
    <>
      <path d="M3 5.4h10M3 10.6h10M6.2 2.6 5.2 13.4M10.8 2.6l-1 10.8" />
    </>
  ),
  type: (
    <>
      <path d="M3 3.2h10M8 3.2v9.6M5.8 12.8h4.4" />
    </>
  ),
  extension: (
    <>
      <path d="M3 6h2.4a1.6 1.6 0 1 1 3.2 0H11v2.6a1.6 1.6 0 1 1 0 3.2V14H3z" />
    </>
  ),
  // Each engine's mark, beside a registration's database: our own drawings,
  // an elephant and a phoenix, not the projects' logos
  "engine-postgres": (
    <>
      <path d="M5.4 5C4 3.8 1.8 4.3 1.8 6.5c0 1.9 1.4 3.1 3.4 2.9" />
      <path d="M10.6 5c1.4-1.2 3.6-.7 3.6 1.5 0 1.9-1.4 3.1-3.4 2.9" />
      <path d="M7.1 11C5.6 10.6 4.8 9.3 4.9 7.4 5 5 6.3 3.4 8 3.4s3 1.6 3.1 4c.1 1.9-.7 3.2-2.2 3.6v1.6c0 .8.5 1.3 1.2 1.1" />
      <path d="M7.1 11v1.2" />
      <path d="M6.6 7.1v.1M9.4 7.1v.1" />
    </>
  ),
  "engine-firebird": (
    <>
      <circle cx="8.6" cy="4.1" r="1.2" />
      <path d="M9.8 4.1h1.3l-1.2.6" />
      <path d="M8.2 5.3c-.6 1.4-.5 3 .3 4.7" />
      <path d="M7.9 7.4C6.6 5.4 4.6 3.6 1.8 2.8c.4 1.6 1.2 2.7 2.4 3.4-.7.1-1.4 0-2-.2.9 1.6 2.6 2.4 4.6 2.4" />
      <path d="M8.6 7.4c1.2-1.6 3-2.8 5.6-3.2-.3 1.5-1 2.5-2 3.2.6.1 1.2 0 1.8-.2-.8 1.5-2.4 2.2-4.2 2.2" />
      <path d="M7.4 10.4c-1 1-1.3 2.3-.8 3.6M8.5 10.4c-.3 1.2-.2 2.4.5 3.6M9.4 10.2c.9.6 1.4 1.6 1.4 2.8" />
    </>
  ),
  chevron: <path d="m6 4 4 4-4 4" />,
  plus: <path d="M8 3v10M3 8h10" />,
  up: <path d="M8 12.6V3.4M4.4 7 8 3.4 11.6 7" />,
  down: <path d="M8 3.4v9.2M4.4 9 8 12.6 11.6 9" />,
  plug: (
    <>
      <path d="M6 2v3M10 2v3M4.2 5h7.6v2.4a3.8 3.8 0 0 1-7.6 0zM8 11.2V14" />
    </>
  ),
  unplug: (
    <>
      <path d="M6 2v3M10 2v3M4.2 5h7.6v2.4a3.8 3.8 0 0 1-7.6 0zM8 11.2V14M2.4 2.4l11.2 11.2" />
    </>
  ),
  refresh: (
    <>
      <path d="M13 3.4v3.2H9.8" />
      <path d="M12.6 6.6A5 5 0 1 0 13 9.4" />
    </>
  ),
  format: <path d="M2.5 3.5h11M2.5 6.5h7M5.5 9.5h8M5.5 12.5h5" />,
  folder: <path d="M2.2 12.6V3.6h4l1.4 1.6h6.2v7.4zM2.2 7h11.6" />,
  save: <path d="M2.8 2.8h8.4l2 2v8.4H2.8zM5.2 2.8v3.4h5V2.8M5 13.2V9.4h6v3.8" />,
  edit: <path d="m10.4 2.8 2.8 2.8-7.4 7.4H3v-2.8zM8.8 4.4l2.8 2.8" />,
  trash: <path d="M3 4.4h10M6.4 4.4V2.8h3.2v1.6M4.4 4.4l.6 8.8h6l.6-8.8" />,
  search: (
    <>
      <circle cx="7" cy="7" r="4.2" />
      <path d="m10.2 10.2 3.4 3.4" />
    </>
  ),
  sql: <path d="M3.5 2h6l3 3v9h-9zM9.5 2v3h3M5.5 8h5M5.5 10.5h3.5" />,
  run: <path d="M5 3.2v9.6L12.6 8z" fill="currentColor" />,
  "run-all": <path d="M2.8 3.6v8.8L8 8zM8 3.6v8.8L13.2 8z" fill="currentColor" />,
  "run-cursor": (
    <>
      <path d="M3.5 3.6v8.8L9 8z" fill="currentColor" />
      <path d="M12 3.4v9.2" />
    </>
  ),
  stop: <rect x="4" y="4" width="8" height="8" rx="1" fill="currentColor" />,
  commit: <path d="m3 8.4 3.2 3.2L13 4.8" />,
  rollback: (
    <>
      <path d="M3.4 6.4h6.4a3.2 3.2 0 0 1 0 6.4H6.4" />
      <path d="m5.8 4 -2.4 2.4 2.4 2.4" />
    </>
  ),
  first: <path d="M4 3.5v9M12 3.5 7 8l5 4.5" />,
  prev: <path d="M10.5 3.5 5.5 8l5 4.5" />,
  next: <path d="M5.5 3.5 10.5 8l-5 4.5" />,
  last: <path d="M12 3.5v9M4 3.5 9 8l-5 4.5" />,
  "fetch-all": <path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3.5 13.5h9" />,
  export: <path d="M8 10V2.5M5 5.5 8 2.5l3 3M3.5 8.5v5h9v-5" />,
  import: <path d="M8 2.5V10M5 7l3 3 3-3M3.5 8.5v5h9v-5" />,
  panel: (
    <>
      <rect x="2.2" y="2.6" width="11.6" height="10.8" rx="1" />
      <path d="M6.2 2.6v10.8" />
    </>
  ),  script: <path d="M3.5 2h6l3 3v9h-9zM9.5 2v3h3M6.4 7.6v4.2l3.4-2.1z" />,
  options: <path d="m4.5 6.5 3.5 3.5 3.5-3.5" />,
  // Sliders: the preferences
  settings: (
    <>
      <path d="M2.5 4.5h5M10.5 4.5h3M2.5 11.5h2M7.5 11.5h6" />
      <circle cx="9" cy="4.5" r="1.5" />
      <circle cx="6" cy="11.5" r="1.5" />
    </>
  ),
  open: <path d="M9 2.5h4.5V7M13.5 2.5 7.5 8.5M11.5 9.5v4h-9v-9h4" />,
  copy: (
    <>
      <rect x="5.5" y="5.5" width="8" height="8" rx="1" />
      <path d="M10.5 5.5v-3h-8v8h3" />
    </>
  ),
  /** The agent: a spark */
  agent: (
    <>
      <path d="M7 2.2c.5 2.6 1.4 3.5 4 4-2.6.5-3.5 1.4-4 4-.5-2.6-1.4-3.5-4-4 2.6-.5 3.5-1.4 4-4z" />
      <path d="M12 9.6c.2 1.2.7 1.7 1.9 1.9-1.2.2-1.7.7-1.9 1.9-.2-1.2-.7-1.7-1.9-1.9 1.2-.2 1.7-.7 1.9-1.9z" />
    </>
  ),
};

/** Per-kind color, so a long mixed list can be scanned by color alone */
export const kindColor: Record<string, string> = {
  database: "text-[#d08a1e]",
  domain: "text-[#8a63d2]",
  table: "text-[#2f7fd8]",
  view: "text-[#1f9c8c]",
  procedure: "text-[#c25b2a]",
  function: "text-[#b9479a]",
  package: "text-[#7a6a32]",
  trigger: "text-[#d4a514]",
  generator: "text-[#4d8a3a]",
  exception: "text-[#cc3d3d]",
  udf: "text-[#7c5cc4]",
  role: "text-[#3b7f9e]",
  index: "text-[#64748b]",
  schema: "text-[#d08a1e]",
  materialized_view: "text-[#1f7f9c]",
  sequence: "text-[#4d8a3a]",
  type: "text-[#8a63d2]",
  extension: "text-[#7a6a32]",
  "engine-postgres": "text-[#4a7fb5]",
  "engine-firebird": "text-[#e0662c]",
};

export function Icon({ name, ...props }: IconProps & { name: string }) {
  return <Svg {...props}>{glyphs[name] ?? glyphs.table}</Svg>;
}
