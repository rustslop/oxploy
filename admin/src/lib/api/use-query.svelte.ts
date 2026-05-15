import { onMount } from "svelte";

interface QueryState<T> {
	data: T | null;
	isLoading: boolean;
	error: string | null;
	refetch: () => Promise<void>;
}

export function useQuery<T>(fetcher: () => Promise<T>, intervalMs?: number): QueryState<T> {
	let data = $state<T | null>(null);
	let isLoading = $state(true);
	let error = $state<string | null>(null);

	async function refetch() {
		try {
			isLoading = data === null;
			const result = await fetcher();
			data = result;
			error = null;
		} catch (e: unknown) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			isLoading = false;
		}
	}

	onMount(() => {
		refetch();
		if (intervalMs) {
			const id = setInterval(refetch, intervalMs);
			return () => clearInterval(id);
		}
	});

	return { get data() { return data; }, get isLoading() { return isLoading; }, get error() { return error; }, refetch };
}
