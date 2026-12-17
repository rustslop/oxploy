<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Plus, Trash2, UserPlus, UserMinus } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import { groupsApi, organizationsApi, type Group, type OrgMember } from "$lib/api/client";

	// A group of the organization (IAM-032) holds permissions, `resource:action`, and capabilities,
	// `resource.capability`, for the users listed in it; every member is in `everyone` without being
	// listed. What a group grants is read on each request, so taking a user out holds at once.
	type Values = { name: string; description: string; permissions: string[]; capabilities: string[] };
	type Member = { id: string; email: string };

	const fields: Field<Values>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "deployers" },
		{ kind: "text", name: "description", label: "Description" },
		{
			kind: "list",
			name: "permissions",
			label: "Permissions",
			placeholder: "application:read",
			help: "One resource:action a line, as application:read or server:execute. The action is create, read, update, delete, execute or admin.",
		},
		{ kind: "list", name: "capabilities", label: "Capabilities", placeholder: "server.terminal" },
	];

	const columns: Column<Group>[] = [
		{ label: "Name", value: (group) => (group.is_everyone ? `${group.name} (every member)` : group.name), class: "font-medium" },
		{ label: "Permissions", value: (group) => group.permissions.join(", ") },
		{ label: "Capabilities", value: (group) => group.capabilities.join(", ") },
		{ label: "Members", value: (group) => group.members.map((member) => member.email).join(", ") },
	];

	const memberColumns: Column<Member>[] = [{ label: "Member", value: (member) => member.email, class: "font-medium" }];

	const empty: Values = { name: "", description: "", permissions: [], capabilities: [] };

	const organizations = useQuery(() => organizationsApi.list());
	const orgId = $derived(organizations.data?.[0]?.id ?? "");
	// Only an admin of the organization reads its groups. The organization is read first, and the
	// groups, and the members of the one group being edited, are read again when what they need arrives.
	const groups = useQuery(async () => (orgId ? groupsApi.list(orgId) : []));
	const members = useQuery(async () => (orgId && editing ? organizationsApi.listMembers(orgId) : []));
	let lastOrg = "";
	$effect(() => {
		const id = orgId;
		if (id === lastOrg) return;
		lastOrg = id;
		untrack(() => void groups.refetch());
	});
	let lastEditing = "";
	$effect(() => {
		const id = editing?.id ?? "";
		if (id === lastEditing) return;
		lastEditing = id;
		untrack(() => void members.refetch());
	});
	// Which capability means something on which kind of resource (IAM-033).
	const matrix = useQuery(() => groupsApi.capabilities());

	const shownFields = $derived(
		fields.map((field): Field<Values> =>
			field.name === "capabilities"
				? {
						...field,
						help: `One resource.capability a line. Valid: ${(matrix.data?.resources ?? [])
							.map((row) => `${row.resource}: ${row.capabilities.join(", ")}`)
							.join("; ")}.`,
					}
				: field,
		),
	);

	let showCreate = $state(false);
	let values = $state<Values>({ ...empty });
	let editing = $state<Group | null>(null);

	function read(group: Group): Values {
		return {
			name: group.name,
			description: group.description ?? "",
			permissions: [...group.permissions],
			capabilities: [...group.capabilities],
		};
	}

	const createMut = useMutation(
		() => groupsApi.create(orgId, { name: values.name.trim(), description: values.description.trim() || undefined, permissions: values.permissions, capabilities: values.capabilities }),
		{
			onSuccess: () => {
				values = { ...empty };
				groups.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(group: Group) => groupsApi.delete(orgId, group.id),
		{
			onSuccess: (_: void, group: Group) => {
				if (editing?.id === group.id) editing = null;
				groups.refetch();
			},
		},
	);

	// A user of the organization who is not in the group yet.
	const outside = $derived(
		(members.data ?? []).filter((member) => !(editing?.members ?? []).some((inGroup) => inGroup.user_id === member.user_id)),
	);

	const addMut = useMutation(
		(userId: string) => groupsApi.addMembers(orgId, editing!.id, [userId]),
		{ onSuccess: (group) => { editing = group; groups.refetch(); } },
	);

	const removeMut = useMutation(
		(userId: string) => groupsApi.removeMember(orgId, editing!.id, userId),
		{
			// A removal answers no body: the member is taken out of the group the page holds.
			onSuccess: (_: void, userId: string) => {
				editing = editing ? { ...editing, members: editing.members.filter((kept) => kept.user_id !== userId) } : null;
				groups.refetch();
			},
		},
	);

	/** Why a write on the members was refused, where the API named no field shown here. */
	const memberError = $derived(addMut.error || removeMut.error);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">Groups</h1>
					<p class="text-sm text-muted-foreground">
						What the users of a group may do. Every member is in <code>everyone</code>; a user in several groups gets the most each of them grants.
					</p>
				</div>
				<Button onclick={() => { showCreate = !showCreate; editing = null; }} disabled={!orgId}>
					<Plus class="size-4" />
					Create Group
				</Button>
			</div>

			{#if organizations.error}
				<p role="alert" class="text-sm text-destructive">{organizations.error}</p>
			{/if}

			{#if showCreate}
				<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl">
					<ResourceForm
						fields={shownFields}
						bind:values
						title="Create Group"
						submitLabel="Create"
						pendingLabel="Creating…"
						pending={createMut.isPending}
						error={createMut.error}
						fieldErrors={createMut.fields}
						onsubmit={() => createMut.mutate()}
						oncancel={() => (showCreate = false)}
					/>
				</div>
			{/if}

			{#if editing}
				{@const group = editing}
				<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl">
					<SettingsForm
						fields={shownFields}
						resource={group}
						title="Edit {group.name}"
						read={read}
						write={(typed) =>
							groupsApi.update(orgId, group.id, {
								name: typed.name.trim(),
								description: typed.description.trim(),
								permissions: typed.permissions,
								capabilities: typed.capabilities,
							})}
						onSaved={(stored) => {
							editing = stored;
							groups.refetch();
						}}
					/>
					{#if !group.is_everyone}
						<h3 class="text-sm font-semibold">Members</h3>
						<ResourceTable
							columns={memberColumns}
							rows={group.members.map((member) => ({ id: member.user_id, email: member.email }))}
							emptyText="No user is listed in the group: it grants nothing yet."
						>
							{#snippet actions(member)}
								<Button variant="ghost" size="sm" disabled={removeMut.isPending} aria-label="Take {member.email} out of the group" title="Take out" onclick={() => removeMut.mutate(member.id)}>
									<UserMinus class="size-4 text-muted-foreground" />
								</Button>
							{/snippet}
						</ResourceTable>
						<h3 class="text-sm font-semibold">Others in the organization</h3>
						<ResourceTable
							columns={memberColumns}
							rows={outside.map((member) => ({ id: member.user_id, email: member.email ?? member.user_id }))}
							loading={members.isLoading}
							error={members.error}
							emptyText={members.data ? "Every member of the organization is in the group." : undefined}
							onRetry={() => members.refetch()}
						>
							{#snippet actions(member)}
								<Button variant="ghost" size="sm" disabled={addMut.isPending} aria-label="Add {member.email} to the group" title="Add" onclick={() => addMut.mutate(member.id)}>
									<UserPlus class="size-4" />
								</Button>
							{/snippet}
						</ResourceTable>
						{#if memberError}
							<p role="alert" class="text-sm text-destructive">{Object.values(addMut.fields).flat().join(" ") || Object.values(removeMut.fields).flat().join(" ") || memberError}</p>
						{/if}
					{/if}
					<div>
						<Button variant="outline" onclick={() => (editing = null)}>Done</Button>
					</div>
				</div>
			{/if}

			<ResourceTable
				{columns}
				rows={groups.data}
				loading={groups.isLoading || organizations.isLoading}
				error={groups.error}
				emptyText="No group yet."
				onRetry={() => groups.refetch()}
			>
				{#snippet actions(group)}
					<Button variant="ghost" size="sm" aria-label="Edit {group.name}" title="Edit" onclick={() => { editing = group; showCreate = false; }}>
						<Pencil class="size-4" />
					</Button>
					{#if !group.is_everyone}
						<Button variant="ghost" size="sm" disabled={deleteMut.isPending} aria-label="Delete {group.name}" title="Delete" onclick={() => deleteMut.mutate(group)}>
							<Trash2 class="size-4 text-destructive" />
						</Button>
					{/if}
				{/snippet}
			</ResourceTable>

			{#if deleteMut.isError}
				<p role="alert" class="text-sm text-destructive">{deleteMut.error}</p>
			{/if}
		</div>
	</Card>
</div>
