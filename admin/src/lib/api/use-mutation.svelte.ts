import { ApiError } from "./client";

interface MutationState {
	isPending: boolean;
	isSuccess: boolean;
	isError: boolean;
	error: string | null;
	fields: Record<string, string[]>;
}

export function useMutation<TVars, TData>(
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
		fields: {},
	});

	function reset() {
		state.isPending = false;
		state.isSuccess = false;
		state.isError = false;
		state.error = null;
		state.fields = {};
	}

	async function mutate(...args: [vars?: TVars]) {
		const vars = args[0] as TVars;
		state.isPending = true;
		state.isSuccess = false;
		state.isError = false;
		state.error = null;
		state.fields = {};
		try {
			const result = await mutationFn(vars);
			state.isSuccess = true;
			options?.onSuccess?.(result, vars);
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			state.error = msg;
			state.isError = true;
			state.fields = e instanceof ApiError ? e.fields : {};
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
		/** The fields the API's problem+json answer refused (`errors`), each with its reasons. */
		get fields() { return state.fields; },
		mutate,
		reset,
	};
}
