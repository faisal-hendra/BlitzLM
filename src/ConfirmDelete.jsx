// Purely presentational: App owns the delete call (status/busy/refresh
// live there). Invoking delete_model here too would delete on the first
// call and fail "not found" on App's second call.
export default function ConfirmDelete({ model, onConfirm, onCancel }) {

  return (
    <div
      className="fixed inset-0 z-100 grid place-items-center p-4 backdrop-blur-[4px]"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-[420px] rounded-2xl border border-border bg-card p-6"
        onClick={(e) => e.stopPropagation()}
      >
        <h2 className="mb-2 text-[18px] font-semibold">Delete model?</h2>
        <p className="mb-5 text-[13.5px] leading-normal text-muted-foreground">
          This will permanently remove <b>{model.name}</b> from the library and
          delete its files from disk. This cannot be undone.
        </p>
        <div className="flex justify-end gap-2">
          <button
            className="inline-flex h-9 min-w-20 cursor-pointer items-center justify-center rounded-full border bg-secondary px-4 font-medium whitespace-nowrap transition-[background-color,opacity] duration-120 ease-[ease] border-border text-secondary-foreground hover:bg-accent"
            type="button"
            onClick={onCancel}
          >
            Cancel
          </button>
          <button
            className="inline-flex h-9 min-w-20 cursor-pointer items-center justify-center rounded-full border bg-secondary px-4 font-medium whitespace-nowrap transition-[background-color,opacity] duration-120 ease-[ease] border-err-border text-err hover:bg-err-hover"
            type="button"
            onClick={onConfirm}
          >
            Delete
          </button>
        </div>
      </div>
    </div>
  );
}
