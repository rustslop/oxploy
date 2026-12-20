<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { serviceUsersApi, type ServiceUser } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";
	import TypedConfirm from "./TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// The service users of one organization (IAM-034, P17.S24): accounts that own API keys
	// and cannot sign in, made and removed from one form.
	let { orgId }: { orgId: string } = $props();

	const users = useQuery(() => serviceUsersApi.list(orgId));

	const columns: Column<ServiceUser>[] = [
		{ label: "Name", value: (row) => row.name, class: "font-medium" },
		{ label: "Address", value: (row) => row.email },
		{ label: "Description", value: (row) => row.description ?? null },
		{ label: "Groups", value: (row) => row.group_ids.length },
	];

	type ServiceUserValues = { name: string; description: string; group_ids: string[] };
	const fields: Field<ServiceUserValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, help: "Lowercase letters, digits, dots, underscores and hyphens." },
		{ kind: "text", name: "description", label: "What it is for" },
		{ kind: "list", name: "group_ids", label: "Group ids", help: "One group id per line. Its keys hold what its groups grant." },
	];
	let values = $state<ServiceUserValues>({ name: "", description: "", group_ids: [] });

	const createMut = useMutation(
		(v: ServiceUserValues) =>
			serviceUsersApi.create(orgId, {
				name: v.name.trim(),
				description: v.description.trim() || undefined,
				group_ids: v.group_ids.map((entry) => entry.trim()).filter(Boolean),
			}),
		{
			onSuccess: () => {
				values = { name: "", description: "", group_ids: [] };
				void users.refetch();
			},
		},
	);

	let userToDelete = $state<ServiceUser | null>(null);
	const deleteMut = useMutation((userId: string) => serviceUsersApi.delete(orgId, userId), {
		onSuccess: () => {
			userToDelete = null;
			void users.refetch();
		},
	});
</script>

<div class="flex flex-col gap-3">
	<ResourceTable columns={columns} rows={users.data} loading={users.isLoading} error={users.error} emptyText="No service user yet." onRetry={() => users.refetch()}>
		{#snippet actions(user)}
			<Button variant="ghost" size="sm" class="text-destructive hover:text-destructive" onclick={() => (userToDelete = user)}>Delete</Button>
		{/snippet}
	</ResourceTable>

	<ResourceForm
		class="max-w-md"
		fields={fields}
		bind:values={values}
		title="New service user"
		submitLabel="Make service user"
		pending={createMut.isPending}
		error={createMut.error}
		fieldErrors={createMut.fields}
		onsubmit={(v) => createMut.mutate(v)}
	/>

	<TypedConfirm
		open={userToDelete !== null}
		title="Delete this service user?"
		description="Its API keys stop working."
		expected={userToDelete?.name ?? ""}
		confirmLabel="Delete service user"
		pending={deleteMut.isPending}
		error={deleteMut.error}
		onconfirm={() => userToDelete && deleteMut.mutate(userToDelete.id)}
		onopenchange={(open) => { if (!open) userToDelete = null; }}
	/>
</div>