<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Schema } from "$lib/api/generated";
	import { databaseApi, type Privilege, type QueryStatsOrder } from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
		DialogFooter,
	} from "$lib/components/ui/dialog";

	let {
		engine,
		serviceId,
		onimport,
		queryStats,
	}: {
		engine: string;
		serviceId: string;
		onimport: (database: string) => void;
		// Whether the engine keeps query statistics; MySQL and MariaDB keep none.
		queryStats: boolean;
	} = $props();

	const PRIVILEGES: { value: Privilege; label: string }[] = [
		{ value: "read", label: "Read the rows" },
		{ value: "write", label: "Read and change the rows" },
		{ value: "ddl", label: "Write, and make tables" },
		{ value: "all", label: "Everything in the database" },
	];

	type LogicalDatabase = Schema<"LogicalDatabase">;
	type LogicalUser = Schema<"LogicalUser">;

	const databasesQuery = useQuery(() => databaseApi(engine).logicalDatabases(serviceId));
	const usersQuery = useQuery(() => databaseApi(engine).users(serviceId));
	const logicalDatabases = $derived(databasesQuery.data ?? []);
	const logicalUsers = $derived(usersQuery.data ?? []);

	const databaseColumns: Column<LogicalDatabase & { id: string }>[] = [
		{ label: "Database", value: (row) => row.name, class: "font-mono text-xs" },
		{ label: "Owner", value: (row) => row.owner },
	];
	const userColumns: Column<LogicalUser & { id: string }>[] = [
		{ label: "User", value: (row) => row.name, class: "font-mono text-xs" },
	];

	const refresh = () => {
		void databasesQuery.refetch();
		void usersQuery.refetch();
	};

	// A drop cannot be undone, so the page asks for the name before the request confirms it.
	let drop = $state<{ kind: "database" | "user"; name: string } | null>(null);
	let dropConfirm = $state("");
	const dropMut = useMutation(
		(target: { kind: "database" | "user"; name: string }) =>
			target.kind === "database"
				? databaseApi(engine).dropLogicalDatabase(serviceId, target.name)
				: databaseApi(engine).dropUser(serviceId, target.name),
		{
			onSuccess: () => {
				drop = null;
				dropConfirm = "";
				refresh();
			},
		},
	);

	type NewDatabase = { name: string };
	let newDatabase = $state<NewDatabase>({ name: "" });
	const newDatabaseFields: Field<NewDatabase>[] = [
		{
			kind: "text",
			name: "name",
			label: "Database name",
			required: true,
			help: "A letter or an underscore, then letters, digits and underscores.",
		},
	];
	const createDatabaseMut = useMutation(
		(_v: void) => databaseApi(engine).createLogicalDatabase(serviceId, newDatabase.name),
		{
			onSuccess: () => {
				newDatabase = { name: "" };
				refresh();
			},
		},
	);

	type NewUser = { username: string; password: string; database: string; privilege: Privilege };
	let newUser = $state<NewUser>({ username: "", password: "", database: "", privilege: "read" });
	const newUserFields = $derived<Field<NewUser>[]>([
		{ kind: "text", name: "username", label: "Username", required: true },
		{ kind: "secret", name: "password", label: "Password", required: true },
		{
			kind: "select",
			name: "database",
			label: "Database it may reach",
			placeholder: "None yet: grant one below",
			options: logicalDatabases.map((row) => ({ value: row.name, label: row.name })),
		},
		{ kind: "select", name: "privilege", label: "What it may do there", options: PRIVILEGES },
	]);
	const createUserMut = useMutation(
		(_v: void) =>
			databaseApi(engine).createUser(serviceId, {
				username: newUser.username,
				password: newUser.password,
				database: newUser.database || undefined,
				privileges: newUser.database ? [newUser.privilege] : [],
			}),
		{
			onSuccess: () => {
				newUser = { username: "", password: "", database: "", privilege: "read" };
				refresh();
			},
		},
	);

	// A grant lets the user into one database alone: every other one is closed to it.
	let grantFor = $state<string | null>(null);
	type Grant = { database: string; privilege: Privilege };
	let grant = $state<Grant>({ database: "", privilege: "read" });
	const grantFields = $derived<Field<Grant>[]>(
		[
			{
				kind: "select",
				name: "database",
				label: "Database",
				required: true,
				placeholder: "Choose a database",
				options: logicalDatabases.map((row) => ({ value: row.name, label: row.name })),
			},
			{ kind: "select", name: "privilege", label: "What it may do there", options: PRIVILEGES },
		],
	);
	const grantMut = useMutation(
		(name: string) => databaseApi(engine).grant(serviceId, name, { database: grant.database, privileges: [grant.privilege] }),
		{
			onSuccess: () => {
				grantFor = null;
			},
		},
	);

	function openGrant(name: string) {
		grant = { database: "", privilege: "read" };
		grantFor = name;
	}

	// The top queries of a PostgreSQL database, from `pg_stat_statements` where it is on.
	let order = $state<QueryStatsOrder>("total_time");
	let limit = $state(20);
	const statsQuery = useQuery<Schema<"QueryStats"> | null>(() =>
		queryStats ? databaseApi(engine).queryStats(serviceId, { order, limit }) : Promise.resolve(null),
	);
	const stats = $derived(statsQuery.data ?? null);
	type QueryRow = {
		id: number;
		query: string;
		calls: string;
		total: string;
		mean: string;
		rows: string;
		cache: string;
	};
	const queryRows = $derived<QueryRow[]>(
		(stats?.items ?? []).map((item, i) => {
			const row = (item ?? {}) as Record<string, unknown>;
			return {
				id: i,
				query: String(row.query ?? ""),
				calls: String(row.calls ?? ""),
				total: String(row.total_exec_time_ms ?? ""),
				mean: String(row.mean_exec_time_ms ?? ""),
				rows: String(row.rows ?? ""),
				cache: String(row.cache_hit_percent ?? ""),
			};
		}),
	);
	const queryColumns: Column<QueryRow>[] = [
		{ label: "Calls", value: (row) => row.calls, class: "font-mono text-xs" },
		{ label: "Total ms", value: (row) => row.total, class: "font-mono text-xs" },
		{ label: "Mean ms", value: (row) => row.mean, class: "font-mono text-xs" },
		{ label: "Rows", value: (row) => row.rows, class: "font-mono text-xs" },
		{ label: "Cache hit %", value: (row) => row.cache, class: "font-mono text-xs" },
		{ label: "Query", value: (row) => row.query, class: "font-mono text-xs" },
	];
</script>

<div class="flex flex-col gap-6">
	<section class="flex flex-col gap-3">
		<h2 class="text-sm font-semibold">Logical databases</h2>
		<ResourceTable
			columns={databaseColumns}
			rows={databasesQuery.isLoading ? null : logicalDatabases.map((row) => ({ ...row, id: row.name }))}
			loading={databasesQuery.isLoading}
			error={databasesQuery.error}
			onRetry={() => databasesQuery.refetch()}
			emptyText="No logical database yet."
		>
			{#snippet actions(row)}
				<Button variant="ghost" size="sm" onclick={() => onimport(row.name)}>Import</Button>
				<Button
					variant="ghost"
					size="sm"
					class="text-destructive"
					onclick={() => {
						dropConfirm = "";
						drop = { kind: "database", name: row.name };
					}}>Drop</Button
				>
			{/snippet}
		</ResourceTable>
		<ResourceForm
			fields={newDatabaseFields}
			values={newDatabase}
			title="Create a database"
			submitLabel="Create"
			pending={createDatabaseMut.isPending}
			error={createDatabaseMut.error}
			fieldErrors={createDatabaseMut.fields}
			onsubmit={() => createDatabaseMut.mutate()}
		/>
	</section>

	<section class="flex flex-col gap-3">
		<h2 class="text-sm font-semibold">Users</h2>
		<ResourceTable
			columns={userColumns}
			rows={usersQuery.isLoading ? null : logicalUsers.map((row) => ({ ...row, id: row.name }))}
			loading={usersQuery.isLoading}
			error={usersQuery.error}
			onRetry={() => usersQuery.refetch()}
			emptyText="No user yet."
		>
			{#snippet actions(row)}
				<Button variant="ghost" size="sm" onclick={() => openGrant(row.name)}>Grant</Button>
				<Button
					variant="ghost"
					size="sm"
					class="text-destructive"
					onclick={() => {
						dropConfirm = "";
						drop = { kind: "user", name: row.name };
					}}>Drop</Button
				>
			{/snippet}
		</ResourceTable>
		<ResourceForm
			fields={newUserFields}
			values={newUser}
			title="Create a user"
			description="A user reaches the database it is granted on, and no other one."
			submitLabel="Create"
			pending={createUserMut.isPending}
			error={createUserMut.error}
			fieldErrors={createUserMut.fields}
			onsubmit={() => createUserMut.mutate()}
		/>
	</section>

	{#if queryStats}
	{#if statsQuery.error}
		<p role="alert" class="text-sm text-destructive">{statsQuery.error}</p>
	{:else if statsQuery.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if stats && !stats.enabled}
		<p class="text-sm text-muted-foreground">{stats.hint}</p>
	{:else}
		<section class="flex flex-col gap-3">
			<h2 class="text-sm font-semibold">Top queries</h2>
			<div class="flex items-end gap-3">
				<div class="grid gap-2">
					<Label for="db-query-order">Order by</Label>
					<select
						id="db-query-order"
						class="dark:bg-input/30 border-input h-8 rounded-lg border bg-transparent px-2.5 text-sm"
						bind:value={order}
					>
						<option value="total_time">Total time</option>
						<option value="calls">Calls</option>
						<option value="mean_time">Mean time</option>
						<option value="rows">Rows</option>
					</select>
				</div>
				<div class="grid gap-2">
					<Label for="db-query-limit">How many</Label>
					<Input id="db-query-limit" type="number" min="1" max="200" bind:value={limit} />
				</div>
				<Button variant="outline" onclick={() => statsQuery.refetch()}>Refresh</Button>
			</div>
			<ResourceTable
				columns={queryColumns}
				rows={queryRows}
				loading={statsQuery.isLoading}
				emptyText="No query recorded yet."
			/>
		</section>
	{/if}
	{/if}
</div>

<Dialog open={grantFor !== null} onOpenChange={(open) => { if (!open) grantFor = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Grant {grantFor}</DialogTitle>
			<DialogDescription>
				The user reaches this database alone afterwards: every other one is closed to it.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<ResourceForm
				fields={grantFields}
				values={grant}
				submitLabel="Grant"
				pending={grantMut.isPending}
				error={grantMut.error}
				fieldErrors={grantMut.fields}
				onsubmit={() => grantFor && grantMut.mutate(grantFor)}
			/>
		</div>
	</DialogContent>
</Dialog>

<Dialog open={drop !== null} onOpenChange={(open) => { if (!open) drop = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Drop {drop?.name}</DialogTitle>
			<DialogDescription>
				A drop removes what the {drop?.kind} holds and cannot be undone. Type its name to confirm.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input placeholder="Type the name to confirm" bind:value={dropConfirm} />
		</div>
		{#if dropMut.isError}
			<p role="alert" class="text-sm text-destructive">{dropMut.error}</p>
		{/if}
		<DialogFooter>
			<Button variant="outline" onclick={() => (drop = null)}>Cancel</Button>
			<Button
				variant="destructive"
				disabled={dropMut.isPending || !drop || dropConfirm !== drop.name}
				onclick={() => drop && dropMut.mutate(drop)}
			>
				{dropMut.isPending ? "Dropping…" : "Drop"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
