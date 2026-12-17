/** The tape-reel mark and VIBECHECK wordmark. The only place the wordmark style is used. */
export function Wordmark({ showText = true }: { showText?: boolean }) {
  return (
    <div className="flex items-center gap-2 text-heading font-extrabold font-stretch-[62%] uppercase tracking-mark">
      <svg aria-hidden viewBox="0 0 20 20" className="h-5 w-5 flex-none">
        <circle cx="10" cy="10" r="8.5" fill="none" stroke="currentColor" strokeWidth="1.5" />
        <circle cx="10" cy="10" r="2" fill="currentColor" />
        <path
          d="M10 3.6v2.6M15.5 13.2l-2.25-1.3M4.5 13.2l2.25-1.3"
          stroke="currentColor"
          strokeWidth="2.6"
          strokeLinecap="round"
        />
      </svg>
      {showText && <span>VibeCheck</span>}
    </div>
  );
}
