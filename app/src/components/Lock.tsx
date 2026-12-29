/** Marks what the administrator's file sets, and this app cannot change. */
export function Lock({ file }: { file: string }) {
  return (
    <span className="inline-flex shrink-0" title={`Set in ${file}`}>
      <svg
        viewBox="0 0 8 10"
        aria-hidden="true"
        focusable="false"
        shapeRendering="crispEdges"
        className="h-4 w-3 fill-muted"
      >
        <path fillRule="evenodd" d="M2 0h4v1h1v3h1v6h-8v-6h1v-3h1zM2 2v2h4v-2h-1v-1h-2v1z" />
      </svg>
      <span className="sr-only">Set in {file}</span>
    </span>
  );
}

/** What the mark means, where there is one to explain. */
export function LockNote({ file }: { file: string }) {
  return (
    <p className="flex items-center gap-2 text-xs text-muted">
      <Lock file={file} />
      <span className="min-w-0 break-words">Set in {file}. Change it there.</span>
    </p>
  );
}
