<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/show-converted-compose.tsx

  Dialog that previews the converted docker-compose file with domain
  additions. Fetches source type on open, displays read-only YAML editor.

  Visual parity: matches Dokploy's ShowConvertedCompose exactly — same
  Dialog with sm:max-w-6xl max-h-[50rem], same Puzzle icon, same loading
  spinner, same empty state, same Refresh button with CodeEditor.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Puzzle from "@lucide/svelte/icons/puzzle";
	import RefreshCw from "@lucide/svelte/icons/refresh-ccw";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useConvertedCompose,
		useFetchSourceType,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ShowConvertedComposeProps {
		/** Compose service ID */
		composeId: string;
	}

	let { composeId }: ShowConvertedComposeProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isOpen = $state(false);

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data: compose, error, refetch } = useConvertedCompose(composeId);
	const fetchSourceMutation = useFetchSourceType();

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (isOpen) {
			fetchSourceMutation.mutate({ compose_id: composeId }).then(() => {
				refetch();
			}).catch(() => {});
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleRefresh() {
		await fetchSourceMutation.mutate({ compose_id: composeId });
		if (fetchSourceMutation.isSuccess) {
			await refetch();
			toast.success("Fetched source type");
		} else if (fetchSourceMutation.isError) {
			toast.error("Error fetching source type");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowConvertedCompose exactly.
  Dialog with sm:max-w-6xl, Puzzle icon trigger button, loading/empty/content states.
-->
<Dialog bind:open={isOpen}>
	<DialogTrigger asChild>
		<Button class="max-lg:w-full" variant="outline">
			<Puzzle class="h-4 w-4" />
			Preview Compose
		</Button>
	</DialogTrigger>
	<DialogContent class="sm:max-w-6xl max-h-[50rem]">
		<DialogHeader>
			<DialogTitle>Converted Compose</DialogTitle>
			<DialogDescription>
				Preview your docker-compose file with added domains. Note: At least
				one domain must be specified for this conversion to take effect.
			</DialogDescription>
		</DialogHeader>

		{#if error}
			<AlertBlock type="error">{error}</AlertBlock>
		{/if}

		<AlertBlock type="info" class="mb-4">
			Preview your docker-compose file with added domains. Note: At least
			one domain must be specified for this conversion to take effect.
		</AlertBlock>

		{#if fetchSourceMutation.isPending}
			<div class="flex flex-row items-center justify-center min-h-[25rem] border p-4 rounded-md">
				<Loader2 class="h-8 w-8 text-muted-foreground mb-2 animate-spin" />
			</div>
		{:else if !compose || compose.length <= 5}
			<div class="border p-4 rounded-md flex flex-col items-center justify-center min-h-[25rem]">
				<Puzzle class="h-8 w-8 text-muted-foreground mb-2" />
				<span class="text-muted-foreground">
					No converted compose data available.
				</span>
			</div>
		{:else}
			<div class="flex flex-row gap-2 justify-end my-4">
				<Button
					variant="secondary"
					onclick={handleRefresh}
				>
					Refresh <RefreshCw class="ml-2 h-4 w-4" />
				</Button>
			</div>
			<pre>
				<CodeEditor
					value={compose || ""}
					language="yaml"
					readonly={true}
					minHeight="500px"
				/>
			</pre>
		{/if}
	</DialogContent>
</Dialog>
