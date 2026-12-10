<script lang="ts">
	import { onMount } from "svelte";
	import type { ServerJobLog } from "$lib/api/client";

	// The log of a job, read again every two seconds while the job is queued or running.
	let {
		read,
		title,
		ondone,
	}: {
		/** Reads the log and the status of the job. */
		read: () => Promise<ServerJobLog>;
		title: string;
		/** The job ended, without an error or with one. */
		ondone?: () => void;
	} = $props();

	const STILL_RUNNING = ["queued", "running", "cancel_requested"];
	let log = $state<ServerJobLog | null>(null);
	let error = $state<string | null>(null);
	let timer: ReturnType<typeof setTimeout> | undefined;

	async function poll() {
		try {
			log = await read();
			error = null;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
			return;
		}
		if (!log || STILL_RUNNING.includes(log.status)) {
			timer = setTimeout(() => void poll(), 2000);
		} else {
			ondone?.();
		}
	}

	onMount(() => {
		void poll();
		return () => clearTimeout(timer);
	});
</script>

<section class="flex flex-col gap-2" aria-label={title}>
	<h3 class="text-sm font-medium">{title}{log ? `: ${log.status}` : ""}</h3>
	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}
	<pre class="max-h-80 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{log?.logs ?? "Waiting for the first line…"}</pre>
</section>
