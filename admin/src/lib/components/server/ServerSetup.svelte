<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/setup-server.tsx
  //!
  //! Server onboarding wizard dialog with tabs for SSH keys, deployment setup,
  //! validation, and security.
  //!
  //! Visual parity: matches Dokploy's SetupServer exactly:
  //!   - Dialog with "Setup Server" title and ServerIcon
  //!   - AlertBlock if no SSH key assigned
  //!   - AlertBlock info about root/sudo access
  //!   - Tabs: SSH Keys, Deployments, Validate, Security
  //!   - SSH Keys tab: public key copy, manual/automatic instructions
  //!   - Deployments tab: setup button + modify script button
  //!   - Validate tab: ValidateServer component
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		CopyIcon,
		ExternalLinkIcon,
		ServerIcon,
		Settings,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import {
		Tabs,
		TabsContent,
		TabsList,
		TabsTrigger,
	} from "$lib/components/ui/tabs";
	import { Label } from "$lib/components/ui/label";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";
	import { cn } from "$lib/utils.js";
	import EditScript from "./EditScript.svelte";
	import ValidateServer from "./ValidateServer.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	interface ServerData {
		id: string;
		name: string;
		ip_address: string;
		port: number;
		username: string;
		ssh_key_id?: string;
		server_type: "deploy" | "build";
		ssh_key?: {
			name: string;
			public_key: string;
		};
	}

	export interface ServerSetupProps {
		/** Server ID to set up */
		serverId: string;
		/** Whether to render as a small icon button (for table rows) */
		asButton?: boolean;
	}

	let {
		serverId,
		asButton = false,
	}: ServerSetupProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let open = $state(false);
	let isDeploying = $state(false);
	let activeTab = $state("ssh-keys");

	// ── Queries ──────────────────────────────────────────────────────────
	const serverQuery = useQuery<ServerData>(
		() => apiFetch(`/servers/${serverId}`),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let server = $derived(serverQuery.data);
	let isBuildServer = $derived(server?.server_type === "build");
	let hasSshKey = $derived(!!server?.ssh_key_id);

	// ── Mutations ────────────────────────────────────────────────────────
	const setupMutation = useMutation<{ server_id: string }, void>(
		() => apiFetch(`/servers/${serverId}/setup`, {
			method: "POST",
		}),
		{
			onSuccess: () => {
				toast.success("Server setup started");
				isDeploying = false;
			},
			onError: (err) => {
				toast.error(err || "Failed to setup server");
				isDeploying = false;
			},
		},
	);

	// ── Handlers ─────────────────────────────────────────────────────────
	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text);
		toast.success("Copied to clipboard");
	}

	async function handleSetupServer() {
		isDeploying = true;
		await setupMutation.mutate({ server_id: serverId });
	}
</script>

<!--
  Visual parity: matches Dokploy's SetupServer dialog exactly.
  Same Dialog with sm:max-w-4xl, same header with ServerIcon + title,
  same conditional SSH key warning, same Tabs layout.
-->
<Dialog bind:open>
	{#if asButton}
		<DialogTrigger>
			<Button variant="outline" size="icon" class="h-9 w-9">
				<Settings class="h-4 w-4" />
			</Button>
		</DialogTrigger>
	{:else}
		<Button
			class="w-full cursor-pointer"
			size="sm"
			onclick={() => { open = true; }}
		>
			Setup Server <Settings class="size-4" />
		</Button>
	{/if}
	<DialogContent class="sm:max-w-4xl">
		<DialogHeader>
			<div class="flex flex-col gap-1.5">
				<DialogTitle class="flex items-center gap-2">
					<ServerIcon class="size-5" /> Setup Server
				</DialogTitle>
				<p class="text-muted-foreground text-sm">
					To setup a server, please click on the button below.
				</p>
			</div>
		</DialogHeader>
		{#if !hasSshKey}
			<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
				<AlertBlock type="warning">
					Please add a SSH Key to your server before setting up the server.
					You can assign a SSH Key to your server in Edit Server.
				</AlertBlock>
			</div>
		{:else if server}
			<div class="grid w-full gap-4">
				<AlertBlock type="info">
					You can connect as root or as a non-root user with passwordless sudo access.
					If using a non-root user, ensure passwordless sudo is configured.
				</AlertBlock>

				<Tabs bind:value={activeTab}>
					<TabsList class={cn(
						"grid w-[700px]",
						isBuildServer
							? "grid-cols-3"
							: "grid-cols-4",
					)}>
						<TabsTrigger value="ssh-keys">SSH Keys</TabsTrigger>
						<TabsTrigger value="deployments">Deployments</TabsTrigger>
						<TabsTrigger value="validate">Validate</TabsTrigger>
						{#if !isBuildServer}
							<TabsTrigger value="audit">Security</TabsTrigger>
						{/if}
					</TabsList>

					<!-- SSH Keys Tab -->
					<TabsContent
						value="ssh-keys"
						class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
					>
						<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
							<p class="text-primary text-base font-semibold">
								You have two options to add SSH Keys to your server:
							</p>

							<ul>
								<li>
									1. Add the public SSH Key when you create a server in your
									preferred provider (Hostinger, Digital Ocean, Hetzner, etc.)
								</li>
								<li>2. Add The SSH Key to Server Manually</li>
							</ul>
							<div class="flex flex-col gap-4 w-full overflow-auto">
								<div class="flex relative flex-col gap-2 overflow-y-auto">
									<div class="text-sm text-primary flex flex-row gap-2 items-center">
										Copy Public Key ({server.ssh_key?.name || "SSH Key"})
										<button
											type="button"
											class="right-2 top-8"
											onclick={() => {
												copyToClipboard(
													server?.ssh_key?.public_key || "Generate a SSH Key",
												);
											}}
										>
											<CopyIcon class="size-4 text-muted-foreground" />
										</button>
									</div>
								</div>
							</div>

							<div class="flex flex-col gap-2 w-full mt-2 border rounded-lg p-4">
								<span class="text-base font-semibold text-primary">
									Automatic process
								</span>
								<a
									href="https://docs.dokploy.com/docs/core/remote-servers/instructions#requirements"
									target="_blank"
									rel="noreferrer"
									class="text-primary flex flex-row gap-2"
								>
									View Tutorial <ExternalLinkIcon class="size-4" />
								</a>
							</div>
							<div class="flex flex-col gap-2 w-full border rounded-lg p-4">
								<span class="text-base font-semibold text-primary">
									Manual process
								</span>
								<ul>
									<li class="items-center flex gap-1">
										1. Login to your server
										<span class="text-primary bg-secondary p-1 rounded-lg">
											ssh {server.username}@{server.ip_address}
										</span>
										<button
											type="button"
											onclick={() => {
												copyToClipboard(
													`ssh ${server?.username}@${server?.ip_address}`,
												);
											}}
										>
											<CopyIcon class="size-4" />
										</button>
									</li>
									<li>
										2. When you are logged in run the following command
										<div class="flex relative flex-col gap-4 w-full mt-2">
											<div class="font-mono opacity-60">
												<CodeEditor
													language="properties"
													value={`echo "${server?.ssh_key?.public_key}" >> ~/.ssh/authorized_keys`}
													readonly={true}
												/>
											</div>
											<button
												type="button"
												class="absolute right-2 top-2"
												onclick={() => {
													copyToClipboard(
														`echo "${server?.ssh_key?.public_key}" >> ~/.ssh/authorized_keys`,
													);
												}}
											>
												<CopyIcon class="size-4" />
											</button>
										</div>
									</li>
									<li class="mt-1">
										3. You're done, you can test the connection by entering
										to the terminal or by setting up the server tab.
									</li>
								</ul>
							</div>
							<div class="flex flex-col gap-2 w-full border rounded-lg p-4">
								<span class="text-base font-semibold text-primary">
									Supported Distros:
								</span>
								<p>
									We strongly recommend to use the following distros to
									ensure the best experience:
								</p>
								<ul>
									<li>1. Ubuntu 24.04 LTS</li>
									<li>2. Ubuntu 23.10 LTS</li>
									<li>3. Ubuntu 22.04 LTS</li>
									<li>4. Ubuntu 20.04 LTS</li>
									<li>5. Ubuntu 18.04 LTS</li>
									<li>6. Debian 12</li>
									<li>7. Debian 11</li>
									<li>8. Debian 10</li>
									<li>9. Fedora 40</li>
									<li>10. CentOS 9</li>
									<li>11. CentOS 8</li>
								</ul>
							</div>
						</div>
					</TabsContent>

					<!-- Deployments Tab -->
					<TabsContent value="deployments">
						<CardContent class="p-0">
							<div class="flex flex-col gap-4">
								<Card class="bg-background">
									<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
										<div class="flex flex-row gap-2 justify-between w-full max-sm:flex-col">
											<div class="flex flex-col gap-1">
												<CardTitle class="text-xl">
													Setup Server
												</CardTitle>
												<CardDescription>
													To setup a server, please click on the button below.
												</CardDescription>
											</div>
										</div>
									</CardHeader>
									<CardContent class="flex flex-col gap-4 min-h-[25vh] items-center">
										<div class="flex flex-col gap-4 items-center h-full max-w-xl mx-auto min-h-[25vh] justify-center">
											<span class="text-sm text-muted-foreground text-center">
												When your server is ready, you can click on the
												button below, to directly run the script we use for
												setup the server or directly modify the script
											</span>
											<div class="flex flex-row gap-2">
												<EditScript serverId={serverId} />
												<Button
													onclick={handleSetupServer}
													disabled={isDeploying}
												>
													{#if isDeploying}
														<Spinner size="sm" />
													{/if}
													Setup Server
												</Button>
											</div>
										</div>
									</CardContent>
								</Card>
							</div>
						</CardContent>
					</TabsContent>

					<!-- Validate Tab -->
					<TabsContent
						value="validate"
						class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
					>
						<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
							<ValidateServer {serverId} isBuildServer={isBuildServer} />
						</div>
					</TabsContent>

					<!-- Security Tab (deploy servers only) -->
					{#if !isBuildServer}
						<TabsContent
							value="audit"
							class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
						>
							<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
								<Card class="bg-background">
									<CardContent class="flex flex-col gap-4 min-h-[25vh] items-center">
										<div class="flex flex-col gap-4 items-center h-full max-w-xl mx-auto min-h-[25vh] justify-center">
											<span class="text-sm text-muted-foreground text-center">
												Security audit features will be available after server setup.
												Run the setup first to enable security scanning.
											</span>
										</div>
									</CardContent>
								</Card>
							</div>
						</TabsContent>
					{/if}
				</Tabs>
			</div>
		{/if}
	</DialogContent>
</Dialog>
