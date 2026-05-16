interface MutationState {
	isPending: boolean;
	isSuccess: boolean;
	isError: boolean;
	error: string | null;
}

export function useMutation<TVars = void, TData = unknown>(
	mutationFn: (vars: TVars) => Promise<TData>,
	options?: {
		onSuccess?: (data: TData, vars: TVars) => void;
		onError?: (error: string) => void;
	},
) {
	let state = $state<MutationState>({
		isPending: false,
		isSuccess: false,
		isError: false,
		error: null,
	});

	async function mutate(vars?: TVars) {
		state.isPending = true;
		state.isSuccess = false;
		state.isError = false;
		state.error = null;
		try {
			const result = await mutationFn(vars as TVars);
			state.isSuccess = true;
			options?.onSuccess?.(result, vars as TVars);
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			state.error = msg;
			state.isError = true;
			options?.onError?.(msg);
		} finally {
			state.isPending = false;
		}
	}

	return {
		get isPending() { return state.isPending; },
		get isSuccess() { return state.isSuccess; },
		get isError() { return state.isError; },
		get error() { return state.error; },
		mutate,
		reset() {
			state.isPending = false;
			state.isSuccess = false;
			state.isError = false;
			state.error = null;
		},
	};
}
