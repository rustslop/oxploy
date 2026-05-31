<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/ports/show-port.tsx

  Port list component displaying configured port mappings for an application.
  Visual parity: matches Dokploy's ShowPorts component exactly — same Card layout,
  same empty state with Rss icon, same port card grid with published/target port,
  publish mode, protocol, and edit/delete action buttons, same Tailwind classes.

  Props:
    applicationId — the application whose ports to display
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Rss from "@lucide/svelte/icons/rss";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import PortForm from "./PortForm.svelte";
	import { portsApi, type Port } from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface PortListProps {
		/** Application ID whose ports to display */
		applicationId: string;
	}

	let { applicationId }: PortListProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data: ports, isLoading, refetch } = useQuery<Port[]>(
		() => portsApi.list(applicationId),
	);

	const deleteMutation = useMutation(portsApi.delete);

	// ── Derived ──────────────────────────────────────────────────────────

	let hasPorts = $derived(ports && ports.length > 0);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDelete(portId: string) {
		try {
			await deleteMutation.mutate(portId);
			toast.success("Port deleted successfully");
			await refetch();
		} catch {
			toast.error("Error deleting port");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowPorts component exactly.
  Card with "Ports" header and description.
  Empty state: centered Rss icon + "No ports configured" text + Add Port button.
  Populated state: info alert + port cards in bordered rows with edit/delete actions.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between flex-wrap gap-4">
		<div>
			<CardTitle class="text-xl">Ports</CardTitle>
			<CardDescription>
				the ports allows you to expose your application to the internet
			</CardDescription>
		</div>

		{#if hasPorts}
			<PortForm {applicationId}>Add Port</PortForm>
		{/if}
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		{#if isLoading}
			<div class="flex justify-center py-10">
				<Spinner size="lg" />
			</div>
		{:else if !hasPorts}
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
				<Rss class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					No ports configured
				</span>
				<PortForm {applicationId}>Add Port</PortForm>
			</div>
		{:else}
			<div class="flex flex-col pt-2 gap-4">
				<AlertBlock type="info">
					Please remember to click Redeploy after adding, editing, or
					deleting the ports to apply the changes.
				</AlertBlock>
				<div class="flex flex-col gap-6">
					{#each ports ?? [] as port (port.id)}
						<div>
							<!--
							  Visual parity: matches Dokploy's port card exactly.
							  Same border rounded-lg p-4, same grid cols layout,
							  same field labels with font-medium and text-sm text-muted-foreground values.
							-->
							<div class="flex w-full flex-col sm:flex-row sm:items-center justify-between gap-4 sm:gap-10 border rounded-lg p-4">
								<div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 flex-col gap-4 sm:gap-8">
									<div class="flex flex-col gap-1">
										<span class="font-medium">Published Port</span>
										<span class="text-sm text-muted-foreground">
											{port.published_port}
										</span>
									</div>
									<div class="flex flex-col gap-1">
										<span class="font-medium">Published Port Mode</span>
										<span class="text-sm text-muted-foreground">
											{port.publish_mode.toUpperCase()}
										</span>
									</div>
									<div class="flex flex-col gap-1">
										<span class="font-medium">Target Port</span>
										<span class="text-sm text-muted-foreground">
											{port.target_port}
										</span>
									</div>
									<div class="flex flex-col gap-1">
										<span class="font-medium">Protocol</span>
										<span class="text-sm text-muted-foreground">
											{port.protocol.toUpperCase()}
										</span>
									</div>
								</div>
								<div class="flex flex-row gap-4">
									<PortForm {applicationId} portId={port.id} />
									<ConfirmDialog
										title="Delete Port"
										description="Are you sure you want to delete this port?"
										variant="destructive"
										confirmLabel="Delete"
										onconfirm={() => handleDelete(port.id)}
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
