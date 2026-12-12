<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { organizationsApi, type OrgMember } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";
	import { Button } from "$lib/components/ui/button";

	// The members of one organization (IAM-007/009, P17.S24): their role and what each may
	// reach. A save sends the role route and the permissions route; the accessed lists are
	// ids, empty meaning the request leaves them unchanged.
	let { orgId }: { orgId: string } = $props();

	const members = useQuery(() => organizationsApi.listMembers(orgId));

	const columns: Column<OrgMember>[] = [
		{ label: "Member", value: (row) => row.email ?? row.user_id },
		{ label: "Role", value: (row) => row.role },
		{ label: "Default", value: (row) => (row.is_default ? "Yes" : "No") },
		{ label: "Joined", value: (row) => row.created_at },
	];

	type MemberValues = {
		role: string;
		can_create_projects: boolean;
		can_access_to_ssh_keys: boolean;
		can_create_services: boolean;
		can_delete_projects: boolean;
		can_delete_services: boolean;
		can_access_to_docker: boolean;
		can_access_to_api: boolean;
		can_access_to_git_providers: boolean;
		can_access_to_traefik_files: boolean;
		can_delete_environments: boolean;
		can_create_environments: boolean;
		accessed_projects: string[];
		accessed_environments: string[];
		accessed_services: string[];
		accessed_servers: string[];
		accessed_git_providers: string[];
	};

	const emptyValues: MemberValues = {
		role: "member",
		can_create_projects: false,
		can_access_to_ssh_keys: false,
		can_create_services: false,
		can_delete_projects: false,
		can_delete_services: false,
		can_access_to_docker: false,
		can_access_to_api: false,
		can_access_to_git_providers: false,
		can_access_to_traefik_files: false,
		can_delete_environments: false,
		can_create_environments: false,
		accessed_projects: [],
		accessed_environments: [],
		accessed_services: [],
		accessed_servers: [],
		accessed_git_providers: [],
	};

	const toggle = (name: keyof MemberValues, label: string): Field<MemberValues> =>
		({ kind: "toggle", name, label }) as Field<MemberValues>;

	const fields: Field<MemberValues>[] = [
		{
			kind: "select",
			name: "role",
			label: "Role",
			options: [
				{ value: "owner", label: "Owner" },
				{ value: "admin", label: "Admin" },
				{ value: "member", label: "Member" },
			],
		},
		toggle("can_create_projects", "Create projects"),
		toggle("can_create_services", "Create services"),
		toggle("can_delete_projects", "Delete projects"),
		toggle("can_delete_services", "Delete services"),
		toggle("can_create_environments", "Create environments"),
		toggle("can_delete_environments", "Delete environments"),
		toggle("can_access_to_ssh_keys", "Access SSH keys"),
		toggle("can_access_to_docker", "Access Docker"),
		toggle("can_access_to_api", "Access the API"),
		toggle("can_access_to_git_providers", "Access git providers"),
		toggle("can_access_to_traefik_files", "Access Traefik files"),
		{ kind: "list", name: "accessed_projects", label: "Projects reached (ids, one per line)", help: "Empty leaves the reach unchanged." },
		{ kind: "list", name: "accessed_environments", label: "Environments reached (ids)" },
		{ kind: "list", name: "accessed_services", label: "Services reached (ids)" },
		{ kind: "list", name: "accessed_servers", label: "Servers reached (ids)" },
		{ kind: "list", name: "accessed_git_providers", label: "Git providers reached (ids)" },
	];

	let editing = $state<OrgMember | null>(null);
	let values = $state<MemberValues>({ ...emptyValues });

	function editMember(member: OrgMember) {
		editing = member;
		values = { ...emptyValues, role: member.role };
	}

	const saveMut = useMutation(
		async (v: MemberValues) => {
			if (!editing) throw new Error("Choose a member first.");
			await organizationsApi.updateMemberRole(orgId, editing.id, v.role);
			const clean = (ids: string[]) => ids.map((id) => id.trim()).filter(Boolean);
			await organizationsApi.updateMemberPermissions(orgId, editing.id, {
				can_create_projects: v.can_create_projects,
				can_access_to_ssh_keys: v.can_access_to_ssh_keys,
				can_create_services: v.can_create_services,
				can_delete_projects: v.can_delete_projects,
				can_delete_services: v.can_delete_services,
				can_access_to_docker: v.can_access_to_docker,
				can_access_to_api: v.can_access_to_api,
				can_access_to_git_providers: v.can_access_to_git_providers,
				can_access_to_traefik_files: v.can_access_to_traefik_files,
				can_delete_environments: v.can_delete_environments,
				can_create_environments: v.can_create_environments,
				accessed_projects: clean(v.accessed_projects).length ? clean(v.accessed_projects) : undefined,
				accessed_environments: clean(v.accessed_environments).length ? clean(v.accessed_environments) : undefined,
				accessed_services: clean(v.accessed_services).length ? clean(v.accessed_services) : undefined,
				accessed_servers: clean(v.accessed_servers).length ? clean(v.accessed_servers) : undefined,
				accessed_git_providers: clean(v.accessed_git_providers).length ? clean(v.accessed_git_providers) : undefined,
			});
			return editing;
		},
		{
			onSuccess: () => {
				editing = null;
				void members.refetch();
			},
		},
	);
</script>

<div class="flex flex-col gap-3">
	<ResourceTable columns={columns} rows={members.data} loading={members.isLoading} error={members.error} emptyText="No member yet." onRetry={() => members.refetch()}>
		{#snippet actions(member)}
			<Button variant="outline" size="sm" onclick={() => editMember(member)}>Edit role and reach</Button>
		{/snippet}
	</ResourceTable>

	{#if editing}
		<ResourceForm
			class="max-w-md"
			fields={fields}
			bind:values={values}
			title="Member {editing.email ?? editing.user_id}"
			submitLabel="Save member"
			pending={saveMut.isPending}
			error={saveMut.error}
			fieldErrors={saveMut.fields}
			onsubmit={(v) => saveMut.mutate(v)}
			oncancel={() => (editing = null)}
		/>
	{/if}
</div>