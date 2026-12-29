function Icon({ children, size = 18 }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

export const ICONS = {
  bolt: (
    <svg
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      className="flex-none"
    >
      <path d="M13 2 4.5 13.5H11L9.8 22l8.7-11.5H12L13 2z" />
    </svg>
  ),
  cube: (
    <Icon>
      <path d="M21 8 12 3 3 8v8l9 5 9-5V8z" />
      <path d="M3 8l9 5 9-5" />
      <path d="M12 13v8" />
    </Icon>
  ),
  import: (
    <Icon>
      <path d="M12 3v11" />
      <path d="m7 10 5 5 5-5" />
      <path d="M4 21h16" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </Icon>
  ),
  folder: (
    <Icon>
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
    </Icon>
  ),
  sliders: (
    <Icon>
      <path d="M4 6h9" />
      <circle cx="17" cy="6" r="2" />
      <path d="M20 6h-1" />
      <path d="M4 12h3" />
      <circle cx="11" cy="12" r="2" />
      <path d="M13 12h7" />
      <path d="M4 18h11" />
      <circle cx="19" cy="18" r="2" />
      <path d="M21 18h-0" />
    </Icon>
  ),
  chat: (
    <Icon>
      <path d="M21 11.5a8.38 8.38 0 0 1-9.5 8.4L4 21l1.1-5.5A8.5 8.5 0 1 1 21 11.5z" />
    </Icon>
  ),
  check: (
    <Icon size="16">
      <path d="m5 12 5 5 9-10" />
    </Icon>
  ),
  play: (
    <Icon size="16">
      <path d="M7 5v14l11-7z" />
    </Icon>
  ),
  stop: (
    <Icon size="15">
      <rect x="6" y="6" width="12" height="12" rx="2" />
    </Icon>
  ),
  trash: (
    <Icon size="14">
      <path d="M4 7h16" />
      <path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
      <path d="M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12" />
      <path d="M10 11v6" />
      <path d="M14 11v6" />
    </Icon>
  ),
  kebab: (
    <Icon size="14">
      <circle cx="12" cy="8" r="1" fill="currentColor" />
      <circle cx="12" cy="12" r="1" fill="currentColor" />
      <circle cx="12" cy="16" r="1" fill="currentColor" />
    </Icon>
  ),
};
