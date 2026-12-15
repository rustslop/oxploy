<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Play, Plus, Square, Terminal as TerminalIcon } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import {
		serversApi,
		terminalsApi,
		type ExecuteResponse,
		type TerminalMode,
		type TerminalSession,
	} from "$lib/api/client";

	// Named terminal sessions (SRV-028, DCK-017). A session is started here and goes on when the
	// browser leaves: whoever may open a terminal on its target attaches to it and reads what it
	// keeps of its past. One command can also be run through the API, which keeps it in the audit log.
	type StartValues = {
		name: string;
		server_id: string;
		container_id: string;
		mode: TerminalMode;
		command: string;
		cols: number | null;
		rows: number | null;
	};
	type RunValues = { server_id: string; container_id: string; command: string; timeout_secs: number | null };

	const startFields: Field<StartValues>[] = [
		{
			kind: "text",
			name: "name",
			label: "Name",
			required: true,
			placeholder: "deploy-shell",
			help: "Letters, digits, dots, underscores and hyphens. The name is unique on the session's target.",
		},
		{ kind: "select", name: "server_id", label: "Server", options: [], required: true },
		{
			kind: "text",
			name: "container_id",
			label: "Container",
			placeholder: "Leave empty for a shell on the server",
			help: "The id or the name of a container on the server, for a terminal inside it.",
		},
		{
			kind: "select",
			name: "mode",
			label: "How a container terminal reaches the container",
			options: [
				{ value: "exec", label: "Start a shell in it" },
				{ value: "attach", label: "Join its main process" },
			],
		},
		{ kind: "text", name: "command", label: "Command", placeholder: "bash, or sh where the container has no bash" },
		{ kind: "number", name: "cols", label: "Columns", min: 1, max: 1000, placeholder: "80" },
		{ kind: "number", name: "rows", label: "Rows", min: 1, max: 1000, placeholder: "24" },
	];

	const runFields: Field<RunValues>[] = [
		{ kind: "select", name: "server_id", label: "Server", options: [], required: true },
		{ kind: "text", name: "container_id", label: "Container", placeholder: "Leave empty to run on the server" },
		{ kind: "text", name: "command", label: "Command", required: true, placeholder: "systemctl status docker" },
		{
			kind: "number",
			name: "timeout_secs",
			label: "Wait at most (seconds)",
			min: 1,
			max: 300,
			placeholder: "30",
			help: "Where the command has not ended by then, it is stopped where it runs.",
		},
	];

	const columns: Column<TerminalSession>[] = [
		{ label: "Name", value: (session) => session.name, class: "font-medium", icon: () => TerminalIcon },
		{ label: "Target", value: (session) => targetOf(session) },
		{ label: "Mode", value: (session) => session.mode },
		{
			label: "State",
			value: (session) =>
				session.state.state === "running" ? "running" : `exited${session.state.exit_code === null ? "" : ` (${session.state.exit_code})`}`,
		},
		{ label: "Attached", value: (session) => session.attached },
		{ label: "Size", value: (session) => `${session.cols}×${session.rows}` },
		{ label: "Started", value: (session) => when(session.created_at) },
	];

	const startEmpty: StartValues = { name: "", server_id: "", container_id: "", mode: "exec", command: "", cols: null, rows: null };
	const runEmpty: RunValues = { server_id: "", container_id: "", command: "", timeout_secs: null };

	const servers = useQuery(() => serversApi.list());
	const sessions = useQuery(() => terminalsApi.list(), 5000);

	function serverName(id: string | null): string {
		if (!id) return "";
		return (servers.data ?? []).find((server) => server.id === id)?.name ?? id;
	}

	function targetOf(session: TerminalSession): string {
		return session.target.kind === "server"
			? `shell on ${serverName(session.target.server_id)}`
			: `${session.target.container_id} on ${session.target.server_id ? serverName(session.target.server_id) : "its server"}`;
	}

	// The panel's own host is offered first, as the Proxy and Servers pages offer it: a
	// container terminal runs in its Docker (a shell on the host itself needs SSH, which
	// only a remote server has, and the API says so where one is asked for).
	const withServers = $derived([
		{ value: "local", label: "This host (the panel's own server)" },
		...(servers.data ?? [])
			.filter((server) => server.id !== "local")
			.map((server) => ({ value: server.id, label: server.name })),
	]);
	const startShown = $derived(
		startFields.map((field): Field<StartValues> =>
			field.name === "server_id" && field.kind === "select" ? { ...field, options: withServers } : field,
		),
	);
	const runShown = $derived(
		runFields.map((field): Field<RunValues> =>
			field.name === "server_id" && field.kind === "select" ? { ...field, options: withServers } : field,
		),
	);

	let showStart = $state(false);
	let start = $state<StartValues>({ ...startEmpty });
	let run = $state<RunValues>({ ...runEmpty });
	let attached = $state<TerminalSession | null>(null);
	let ending = $state<TerminalSession | null>(null);
	let executed = $state<ExecuteResponse | null>(null);

	const startMut = useMutation(
		() =>
			terminalsApi.start({
				name: start.name.trim(),
				server_id: start.server_id,
				...(start.container_id.trim()
					? {
							container_id: start.container_id.trim(),
							mode: start.mode,
							...(start.command.trim() && start.mode === "exec" ? { command: start.command.trim() } : {}),
						}
					: {}),
				...(start.cols === null ? {} : { cols: start.cols }),
				...(start.rows === null ? {} : { rows: start.rows }),
			}),
		{
			onSuccess: (session) => {
				attached = session;
				start = { ...startEmpty };
				sessions.refetch();
			},
		},
	);

	const endMut = useMutation(
		(session: TerminalSession) => terminalsApi.end(session.id),
		{
			onSuccess: (_: void, session: TerminalSession) => {
				ending = null;
				if (attached?.id === session.id) attached = null;
				sessions.refetch();
			},
		},
	);

	const executeMut = useMutation(
		() =>
			terminalsApi.execute({
				server_id: run.server_id,
				command: run.command,
				...(run.container_id.trim() ? { container_id: run.container_id.trim() } : {}),
				...(run.timeout_secs === null ? {} : { timeout_secs: run.timeout_secs }),
			}),
		{ onSuccess: (result) => (executed = result) },
	);

	const wsProto = $derived(window.location.protocol === "https:" ? "wss:" : "ws:");

	/** Why a request was refused: the reasons under a field this form does not show, else its message. */
	function refused(errors: Record<string, string[]>, shown: { name: string }[], message: string | null): string | null {
		const rest = Object.entries(errors)
			.filter(([name]) => !shown.some((field) => field.name === name))
			.map(([, reasons]) => reasons.join(" "))
			.join(" ");
		return rest || message;
	}

	function when(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime())
			? iso
			: date.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">Terminals</h1>
					<p class="text-sm text-muted-foreground">
						Named terminal sessions that go on when the browser leaves. Anyone who may open a terminal on the
						target attaches to the same session and reads what it keeps of its past.
					</p>
				</div>
				<Button onclick={() => { showStart = !showStart; attached = null; }}>
					<Plus class="size-4" />
					Start Session
				</Button>
			</div>

			{#if showStart}
				<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl">
					<ResourceForm
						fields={startShown}
						bind:values={start}
						title="Start a session"
						description="The process starts now. A session is not ended by leaving this page: end it from the table."
						submitLabel="Start"
						pendingLabel="Starting…"
						loading={servers.isLoading}
						pending={startMut.isPending}
						error={refused(startMut.fields, startFields, startMut.error)}
						fieldErrors={startMut.fields}
						onsubmit={() => startMut.mutate()}
						oncancel={() => (showStart = false)}
					/>
					{#if servers.error}
						<p role="alert" class="text-sm text-destructive">{servers.error}</p>
					{/if}
				</div>
			{/if}

			{#if attached}
				{@const session = attached}
				<section class="flex flex-col gap-3" aria-label="Session {session.name}">
					<div class="flex items-center justify-between gap-2">
						<h2 class="text-sm font-semibold">{session.name}: {targetOf(session)}</h2>
						<Button variant="outline" size="sm" onclick={() => attached = null}>Close this view</Button>
					</div>
					<TerminalComponent wsUrl={`${wsProto}//${window.location.host}/ws/terminals/${session.id}`} cols={session.cols} rows={session.rows} />
				</section>
			{/if}

			<ResourceTable
				{columns}
				rows={sessions.data}
				loading={sessions.isLoading}
				error={sessions.error}
				emptyText="No session is open. The panel forgets its sessions when it restarts."
				onRetry={() => sessions.refetch()}
			>
				{#snippet actions(session)}
					<Button
						variant="ghost"
						size="sm"
						aria-label="Attach to {session.name}"
						title="Attach: open the session here, with what it keeps of its past"
						onclick={() => { attached = session; showStart = false; }}
					>
						<Play class="size-4" />
					</Button>
					<Button variant="ghost" size="sm" aria-label="End {session.name}" title="End the session" onclick={() => ending = session}>
						<Square class="size-4 text-destructive" />
					</Button>
				{/snippet}
			</ResourceTable>

			<section class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl" aria-label="Run a command">
				<ResourceForm
					fields={runShown}
					bind:values={run}
					title="Run a command"
					description="Once, on a server or in a container, with no terminal. Every run is one row of the audit log."
					submitLabel="Run"
					pendingLabel="Running…"
					loading={servers.isLoading}
					pending={executeMut.isPending}
					error={refused(executeMut.fields, runFields, executeMut.error)}
					fieldErrors={executeMut.fields}
					onsubmit={() => {
						executed = null;
						executeMut.mutate();
					}}
				/>
				{#if executed}
					<p class="text-sm">
						{#if executed.timed_out}
							The panel stopped waiting after {executed.duration_ms} ms and ended the command where it ran.
						{:else}
							Exited with {executed.exit_code} after {executed.duration_ms} ms.
						{/if}
						{#if executed.truncated}
							More was written than is shown.
						{/if}
					</p>
					{#if executed.stderr}
						<h3 class="text-sm font-medium">stderr</h3>
						<pre class="max-h-60 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{executed.stderr}</pre>
					{/if}
					<h3 class="text-sm font-medium">stdout</h3>
					<pre class="max-h-60 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{executed.stdout || "Nothing was written."}</pre>
				{/if}
			</section>
		</div>
	</Card>
</div>

<TypedConfirm
	open={ending !== null}
	title="End {ending?.name ?? "the session"}?"
	description="What runs in the session ends, the browsers attached to it are told, and what it kept of the past is gone."
	expected={ending?.name ?? ""}
	confirmLabel="End"
	pending={endMut.isPending}
	error={endMut.error}
	onconfirm={() => ending && endMut.mutate(ending)}
	onopenchange={(open) => {
		if (!open) {
			ending = null;
			endMut.reset();
		}
	}}
/>
