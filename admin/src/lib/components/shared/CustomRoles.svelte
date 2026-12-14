<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { customRolesApi, type CustomRole } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";
	import TypedConfirm from "./TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// The custom roles (IAM-010, P17.S24): a name, a description and permissions as
	// "resource:action" lines, made and changed from one form.
	const roles = useQuery(() => customRolesApi.list());

	const columns: Column<CustomRole>[] = [
		{ label: "Name", value: (row) => row.name, class: "font-medium" },
		{ label: "Description", value: (row) => row.description ?? null },
		{ label: "Permissions", value: (row) => row.permissions.length },
		{ label: "Members", value: (row) => row.member_count },
	];

	type RoleValues = { name: string; description: string; permissions: string[] };
	const emptyRole: RoleValues = { name: "", description: "", permissions: [] };
	const fields: Field<RoleValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{ kind: "text", name: "description", label: "Description" },
		{ kind: "list", name: "permissions", label: "Permissions", help: "One resource:action per line, such as application:read." },
	];
	let values = $state<RoleValues>({ ...emptyRole });
	let editingId = $state<string | null>(null);

	function editRole(role: CustomRole) {
		editingId = role.id;
		values = { name: role.name, description: role.description ?? "", permissions: [...role.permissions] };
	}
	function resetForm() {
		editingId = null;
		values = { ...emptyRole };
	}

	const saveMut = useMutation(
		(v: RoleValues) => {
			const body = {
				name: v.name.trim(),
				description: v.description.trim() || undefined,
				permissions: v.permissions.map((entry) => entry.trim()).filter(Boolean),
			};
			return editingId ? customRolesApi.update(editingId, body) : customRolesApi.create(body);
		},
		{
			onSuccess: () => {
				resetForm();
				void roles.refetch();
			},
		},
	);

	let roleToDelete = $state<CustomRole | null>(null);
	const deleteMut = useMutation((id: string) => customRolesApi.delete(id), {
		onSuccess: () => {
			roleToDelete = null;
			void roles.refetch();
		},
	});
</script>

<div class="flex flex-col gap-3">
	<ResourceTable columns={columns} rows={roles.data} loading={roles.isLoading} error={roles.error} emptyText="No custom role yet." onRetry={() => roles.refetch()}>
		{#snippet actions(role)}
			<Button variant="outline" size="sm" onclick={() => editRole(role)}>Edit</Button>
			<Button variant="ghost" size="sm" class="text-destructive hover:text-destructive" onclick={() => (roleToDelete = role)}>Delete</Button>
		{/snippet}
	</ResourceTable>

	<ResourceForm
		class="max-w-md"
		fields={fields}
		bind:values={values}
		title={editingId ? "Edit custom role" : "New custom role"}
		submitLabel={editingId ? "Save role" : "Make role"}
		pending={saveMut.isPending}
		error={saveMut.error}
		fieldErrors={saveMut.fields}
		onsubmit={(v) => saveMut.mutate(v)}
		oncancel={editingId ? resetForm : undefined}
	/>

	<TypedConfirm
		open={roleToDelete !== null}
		title="Delete this custom role?"
		description="Members assigned it lose its permissions."
		expected={roleToDelete?.name ?? ""}
		confirmLabel="Delete role"
		pending={deleteMut.isPending}
		error={deleteMut.error}
		onconfirm={() => roleToDelete && deleteMut.mutate(roleToDelete.id)}
		onopenchange={(open) => { if (!open) roleToDelete = null; }}
	/>
</div>