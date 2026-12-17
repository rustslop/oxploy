<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { destinationsApi, organizationsApi, type Destination } from "$lib/api/client";
	type Values = { name: string; endpoint: string; bucket: string; region: string; access_key: string; secret_access_key: string };
	const empty: Values = { name: "", endpoint: "", bucket: "", region: "", access_key: "", secret_access_key: "" };
	const fields: Field<Values>[] = [
		{ name: "name", label: "Name", kind: "text", required: true }, { name: "endpoint", label: "Endpoint URL", kind: "text", required: true },
		{ name: "bucket", label: "Bucket name", kind: "text", required: true }, { name: "region", label: "Region (e.g. us-east-1)", kind: "text", required: true },
		{ name: "access_key", label: "Access Key", kind: "text", required: true }, { name: "secret_access_key", label: "Secret Access Key", kind: "secret", required: true },
	];
	const columns: Column<Destination>[] = [
		{ label: "Name", value: (d) => d.name, class: "font-medium" },
		{ label: "Bucket", value: (d) => d.bucket },
		{ label: "Region", value: (d) => d.region },
		{ label: "Endpoint", value: (d) => d.endpoint, class: "text-muted-foreground" },
	];
	let showCreate = $state(false);
	let values = $state<Values>({ ...empty });
	const destinations = useQuery(() => destinationsApi.list());
	const organizations = useQuery(() => organizationsApi.list());
	const organizationId = $derived(organizations.data?.[0]?.id ?? "default");
	const createMut = useMutation(() => destinationsApi.create({ ...values, organization_id: organizationId }), {
		onSuccess: () => { destinations.refetch(); values = { ...empty }; showCreate = false; },
	});
	const deleteMut = useMutation((id: string) => destinationsApi.delete(id), { onSuccess: () => destinations.refetch() });
</script>
<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
	<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
		<div class="flex items-center justify-between">
			<h1 class="text-2xl font-semibold tracking-tight">S3 Destinations</h1>
			<Button onclick={() => (showCreate = !showCreate)}><Plus class="size-4" /> Add Destination</Button>
		</div>
		{#if showCreate}
			<ResourceForm class="max-w-md border rounded-lg p-4" {fields} bind:values submitLabel="Create" pendingLabel="Creating…" pending={createMut.isPending} error={createMut.error} fieldErrors={createMut.fields} onsubmit={() => createMut.mutate()} />
		{/if}
		<ResourceTable {columns} rows={destinations.data} loading={destinations.isLoading} error={destinations.error} emptyText="No S3 destinations configured" onRetry={() => destinations.refetch()}>
			{#snippet actions(destination)}
				<Button variant="ghost" size="sm" onclick={() => deleteMut.mutate(destination.id)} aria-label="Delete {destination.name}" title="Delete"><Trash2 class="size-4 text-destructive" /></Button>
			{/snippet}
		</ResourceTable>
	</div>
</Card>
