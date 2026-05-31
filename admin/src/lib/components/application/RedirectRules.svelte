<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/redirects/show-redirects.tsx

  Redirect rules configuration panel for an application.
  Visual parity: matches Dokploy's ShowRedirects component exactly —
  same Card layout, same empty state with Split icon, same redirect
  list items showing regex/replacement/permanent in a bordered row,
  same edit and delete action buttons, same Tailwind classes.

  Props:
    applicationId — the application whose redirects are displayed
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import Split from "@lucide/svelte/icons/split";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import RedirectForm from "./RedirectForm.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { redirectsApi, type Redirect } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface RedirectRulesProps {
		/** Application ID */
		applicationId: string;
	}

	let { applicationId }: RedirectRulesProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, refetch } = useQuery<Redirect[]>(
		() => redirectsApi.list(applicationId),
		30000,
	);

	// ── Mutations ────────────────────────────────────────────────────────

	const deleteMutation = useMutation<string, Response>(
		(id) => redirectsApi.delete(id),
	);

	// ── Derived ──────────────────────────────────────────────────────────

	let redirects = $derived(data ?? []);
	let hasRedirects = $derived(redirects.length > 0);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDelete(redirectId: string) {
		try {
			await deleteMutation.mutate(redirectId);
			toast.success("Redirect deleted successfully");
			await refetch();
		} catch {
			toast.error("Error deleting redirect");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowRedirects component exactly.
  Card with "Redirects" header + description, add button in header when
  redirects exist, empty state with Split icon when none exist, bordered
  rows with grid of regex/replacement/permanent + edit/delete actions.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between flex-wrap gap-4">
		<div>
			<CardTitle class="text-xl">Redirects</CardTitle>
			<CardDescription>
				If you want to redirect requests to this application use the
				following config to setup the redirects
			</CardDescription>
		</div>

		{#if hasRedirects}
			<RedirectForm {applicationId} onsaved={refetch}>
				Add Redirect
			</RedirectForm>
		{/if}
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		{#if !hasRedirects}
			<!--
			  Visual parity: matches Dokploy's empty state exactly —
			  same centered layout, same Split icon at size-8, same text.
			-->
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
				<Split class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					No redirects configured
				</span>
				<RedirectForm {applicationId} onsaved={refetch}>
					Add Redirect
				</RedirectForm>
			</div>
		{:else}
			<!--
			  Visual parity: matches Dokploy's redirect list exactly —
			  same flex-col gap-6 layout, same bordered rounded-lg p-4 rows,
			  same grid-cols-1 sm:grid-cols-2 md:grid-cols-3 for fields,
			  same edit (ghost/hover:blue) + delete (ghost/hover:red) buttons.
			-->
			<div class="flex flex-col pt-2">
				<div class="flex flex-col gap-6">
					{#each redirects as redirect (redirect.id)}
						<div>
							<div class="flex w-full flex-col sm:flex-row sm:items-center justify-between gap-4 sm:gap-10 border rounded-lg p-4">
								<div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 flex-col gap-4 sm:gap-8">
									<div class="flex flex-col gap-1">
										<span class="font-medium">Regex</span>
										<span class="text-sm text-muted-foreground">
											{redirect.regex}
										</span>
									</div>
									<div class="flex flex-col gap-1">
										<span class="font-medium">Replacement</span>
										<span class="text-sm text-muted-foreground">
											{redirect.replacement}
										</span>
									</div>
									<div class="flex flex-col gap-1">
										<span class="font-medium">Permanent</span>
										<span class="text-sm text-muted-foreground">
											{redirect.permanent ? "Yes" : "No"}
										</span>
									</div>
								</div>
								<div class="flex flex-row gap-4">
									<RedirectForm
										{applicationId}
										redirectId={redirect.id}
										onsaved={refetch}
									/>

									<ConfirmDialog
										title="Delete Redirect"
										description="Are you sure you want to delete this redirect?"
										variant="destructive"
										confirmLabel="Delete"
										onconfirm={() => handleDelete(redirect.id)}
									>
										<Button
											variant="ghost"
											size="icon"
											class="group hover:bg-red-500/10"
											disabled={deleteMutation.isPending}
										>
											<Trash2 class="size-4 text-primary group-hover:text-red-500" />
										</Button>
									</ConfirmDialog>
								</div>
							</div>
						</div>
					{/each}
				</div>
			</div>
		{/if}
	</CardContent>
</Card>
