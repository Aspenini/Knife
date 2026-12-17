export interface ConfirmRequest {
  title: string;
  body: string;
  confirm?: string;
  danger?: boolean;
  /** Optional checkbox, e.g. "Also delete files". */
  option?: string;
  /** Whether the checkbox starts ticked. */
  optionDefault?: boolean;
  resolve: (r: { ok: boolean; option: boolean }) => void;
}

class ConfirmState {
  current = $state<ConfirmRequest | null>(null);
}

export const confirmState = new ConfirmState();

export function confirm(opts: Omit<ConfirmRequest, "resolve">): Promise<{ ok: boolean; option: boolean }> {
  return new Promise((resolve) => {
    confirmState.current = { ...opts, resolve };
  });
}
