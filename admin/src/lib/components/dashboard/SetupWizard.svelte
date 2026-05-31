<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/welcome-stripe/welcome-subscription.tsx
  //! And: dokploy/apps/dokploy/components/dashboard/settings/billing/show-welcome-dokploy.tsx
  //!
  //! Multi-step setup wizard for first-time Oxploy setup.
  //! Mirrors Dokploy's WelcomeSubscription stepper pattern exactly:
  //!   - Dialog-based full-screen wizard (sm:max-w-7xl min-h-[75vh])
  //!   - Stepper nav with numbered circle buttons, separator lines, and step titles
  //!   - Step indicator: "Step N of M" counter
  //!   - Footer with "Skip for now" (secondary), "Back" (secondary, disabled on first),
  //!     and "Next"/"Complete" (primary) buttons
  //!   - Steps: Welcome/Requisites -> Profile -> Connect Server -> Setup -> Verify -> Complete
  //!
  //! Visual parity: matches Dokploy's welcome-subscription.tsx layout exactly:
  //!   - DialogContent: "sm:max-w-7xl min-h-[75vh]"
  //!   - Step nav: "flex items-center justify-between gap-2" with ol list
  //!   - Step buttons: "flex size-10 items-center justify-center rounded-full border-2 border-border"
  //!   - Separator: flex-1, bg-primary when completed, bg-muted when pending
  //!   - Footer: "flex items-center justify-between w-full" with Back/Next buttons
-->
<script lang="ts">
	import { push } from "svelte-spa-router";
	import { cn } from "$lib/utils.js";
	import {
		BookOpen,
		CheckCircle2,
		Database,
		GitMerge,
		Globe,
		Loader2,
		Plug,
		Puzzle,
		Server,
		Settings,
		Shield,
		Users,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { Separator } from "$lib/components/ui/separator";
	import { Card, CardContent, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Badge } from "$lib/components/ui/badge";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch, apiFetchList } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	/** A single step definition in the wizard */
	export interface WizardStep {
		/** Unique step identifier */
		id: string;
		/** Step title displayed in the stepper nav */
		title: string;
		/** Short description */
		description: string;
	}

	/** Props for the SetupWizard component */
	export interface SetupWizardProps {
		/** Whether the wizard dialog is open (bindable) */
		open?: boolean;
		/** Callback when open state changes */
		onopenchange?: (open: boolean) => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		open = $bindable(true),
		onopenchange,
		class: className,
	}: SetupWizardProps = $props();

	// ── Step definitions (matches Dokploy's 6 steps exactly) ────────────
	const steps: WizardStep[] = [
		{ id: "welcome", title: "Welcome", description: "Get started with Oxploy" },
		{ id: "profile", title: "Profile", description: "Set up your admin account" },
		{ id: "server", title: "Server", description: "Connect your first server" },
		{ id: "setup", title: "Setup", description: "Setup your server" },
		{ id: "verify", title: "Verify", description: "Verify your server" },
		{ id: "complete", title: "Complete", description: "Setup complete" },
	];

	// ── State ────────────────────────────────────────────────────────────
	let currentStepIndex = $state(0);
	let isSubmitting = $state(false);
	let stepErrors = $state<Record<string, string>>({});

	// Profile form state
	let profileEmail = $state("");
	let profileFirstName = $state("");
	let profileLastName = $state("");
	let profilePassword = $state("");

	// Server form state
	let serverName = $state("My First Server");
	let serverDescription = $state("Oxploy Server");
	let serverIpAddress = $state("");
	let serverPort = $state("22");
	let serverUsername = $state("root");
	let serverSshKeyId = $state("");

	// ── Data fetching ────────────────────────────────────────────────────
	const sshKeysQuery = useQuery<{ id: string; name: string; public_key: string }[]>(
		() => apiFetchList("/ssh-keys"),
	);

	const serversQuery = useQuery<{ id: string; name: string }[]>(
		() => apiFetchList("/servers"),
	);

	// ── Mutations ────────────────────────────────────────────────────────
	const updateProfileMutation = useMutation<{ email: string; first_name: string; last_name: string; password?: string }, void>(
		(vars) => apiFetch("/users/me", {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);

	const createServerMutation = useMutation<{
		name: string;
		description: string;
		ip_address: string;
		port: number;
		username: string;
		ssh_key_id: string;
	}, { id: string }>(
		(vars) => apiFetch("/servers", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let currentStep = $derived(steps[currentStepIndex]);
	let isFirst = $derived(currentStepIndex === 0);
	let isLast = $derived(currentStepIndex === steps.length - 1);
	let stepCounter = $derived(`Step ${currentStepIndex + 1} of ${steps.length}`);

	let sshKeys = $derived(
		(sshKeysQuery.data as { id: string; name: string; public_key: string }[] | null) ?? [],
	);

	let servers = $derived(
		(serversQuery.data as { id: string; name: string }[] | null) ?? [],
	);

	// ── Handlers ─────────────────────────────────────────────────────────
	function handleOpenChange(value: boolean) {
		open = value;
		onopenchange?.(value);
	}

	function goToStep(index: number) {
		if (index >= 0 && index < steps.length) {
			currentStepIndex = index;
		}
	}

	function goNext() {
		if (isLast) {
			handleOpenChange(false);
			push("/dashboard/home");
		} else {
			currentStepIndex++;
		}
	}

	function goPrev() {
		if (!isFirst) {
			currentStepIndex--;
		}
	}

	function skipWizard() {
		handleOpenChange(false);
		push("/dashboard/home");
	}

	async function handleProfileSubmit() {
		isSubmitting = true;
		stepErrors = {};
		try {
			await updateProfileMutation.mutate({
				email: profileEmail,
				first_name: profileFirstName,
				last_name: profileLastName,
				password: profilePassword || undefined,
			});
			goNext();
		} catch (e) {
			stepErrors = { profile: e instanceof Error ? e.message : "Failed to update profile" };
		} finally {
			isSubmitting = false;
		}
	}

	async function handleServerSubmit() {
		isSubmitting = true;
		stepErrors = {};
		try {
			await createServerMutation.mutate({
				name: serverName,
				description: serverDescription,
				ip_address: serverIpAddress.trim(),
				port: parseInt(serverPort, 10) || 22,
				username: serverUsername || "root",
				ssh_key_id: serverSshKeyId,
			});
			await serversQuery.refetch();
			goNext();
		} catch (e) {
			stepErrors = { server: e instanceof Error ? e.message : "Failed to create server" };
		} finally {
			isSubmitting = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's WelcomeSubscription component exactly.
  Same Dialog structure, same sm:max-w-7xl min-h-[75vh] content size,
  same stepper nav with numbered buttons and separator lines,
  same footer layout with Back/Next/Skip buttons.
-->
<Dialog bind:open onOpenChange={handleOpenChange}>
	<DialogContent class="sm:max-w-7xl min-h-[75vh]">
		<DialogHeader>
			<DialogTitle class="text-2xl text-center">
				Welcome to Oxploy
			</DialogTitle>
			<DialogDescription class="text-center max-w-xl mx-auto">
				Thank you for choosing Oxploy! Before you dive in, you'll need to
				configure your server to unlock all the features we offer.
			</DialogDescription>
		</DialogHeader>

		<div class="grid gap-4">
			<!-- Step counter -->
			<div class="flex justify-between">
				<h2 class="text-lg font-semibold">Steps</h2>
				<div class="flex items-center gap-2">
					<span class="text-sm text-muted-foreground">{stepCounter}</span>
					<div></div>
				</div>
			</div>

			<!-- Stepper navigation -->
			<nav aria-label="Setup Steps" class="group my-4">
				<ol class="flex items-center justify-between gap-2">
					{#each steps as step, index}
						<li class="flex items-center gap-4 flex-shrink-0">
							<Button
								type="button"
								role="tab"
								variant={index <= currentStepIndex ? "secondary" : "ghost"}
								aria-current={currentStep.id === step.id ? "step" : undefined}
								aria-posinset={index + 1}
								aria-setsize={steps.length}
								aria-selected={currentStep.id === step.id}
								class="flex size-10 items-center justify-center rounded-full border-2 border-border"
								onclick={() => goToStep(index)}
							>
								{#if index < currentStepIndex}
									<CheckCircle2 class="size-4" />
								{:else}
									{index + 1}
								{/if}
							</Button>
							<span class="text-sm font-medium">{step.title}</span>
						</li>
						{#if index < steps.length - 1}
							<Separator
								class={cn(
									"flex-1",
									index < currentStepIndex ? "bg-primary" : "bg-muted",
								)}
							/>
						{/if}
					{/each}
				</ol>
			</nav>

			<!-- Step content -->
			{#if currentStep.id === "welcome"}
				<!-- Welcome / Requisites step (matches Dokploy's requisites step) -->
				<div class="flex flex-col gap-2 border p-4 rounded-lg">
					<span class="text-primary text-base font-bold">
						Before getting started, please follow the steps below to ensure the best experience:
					</span>
					<div>
						<p class="text-primary text-sm font-medium">Supported Distributions:</p>
						<ul class="list-inside list-disc pl-4 text-sm text-muted-foreground mt-4">
							<li>Ubuntu 24.04 LTS</li>
							<li>Ubuntu 23.10</li>
							<li>Ubuntu 22.04 LTS</li>
							<li>Ubuntu 20.04 LTS</li>
							<li>Ubuntu 18.04 LTS</li>
							<li>Debian 12</li>
							<li>Debian 11</li>
							<li>Debian 10</li>
							<li>Fedora 40</li>
							<li>CentOS 9</li>
							<li>CentOS 8</li>
						</ul>
					</div>
					<div>
						<p class="text-primary text-sm font-medium">
							You will need to purchase or rent a Virtual Private Server (VPS) to proceed.
						</p>
						<ul class="list-inside list-disc pl-4 text-sm text-muted-foreground mt-4">
							<li>DigitalOcean</li>
							<li>Hetzner</li>
							<li>Vultr</li>
							<li>Linode</li>
							<li>Hostinger</li>
						</ul>
						<AlertBlock type="info" class="mt-4 px-4">
							You are free to use whatever provider, but we recommend using a VPS with at least 2 GB of RAM.
						</AlertBlock>
					</div>
				</div>
			{:else if currentStep.id === "profile"}
				<!-- Profile setup step (matches Dokploy's create-ssh-key / profile pattern) -->
				<Card class="bg-background">
					<CardContent class="pt-6">
						<form
							class="grid w-full gap-4"
							onsubmit={(e) => { e.preventDefault(); handleProfileSubmit(); }}
						>
							{#if stepErrors.profile}
								<AlertBlock type="error">{stepErrors.profile}</AlertBlock>
							{/if}
							<div class="grid grid-cols-2 gap-4">
								<div class="flex flex-col gap-2">
									<Label for="setup-first-name">First Name</Label>
									<Input id="setup-first-name" placeholder="John" bind:value={profileFirstName} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="setup-last-name">Last Name</Label>
									<Input id="setup-last-name" placeholder="Doe" bind:value={profileLastName} />
								</div>
							</div>
							<div class="flex flex-col gap-2">
								<Label for="setup-email">Email</Label>
								<Input id="setup-email" type="email" placeholder="admin@example.com" bind:value={profileEmail} required />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="setup-password">Password</Label>
								<Input id="setup-password" type="password" placeholder="Enter a secure password" bind:value={profilePassword} />
							</div>
							<div class="flex justify-end">
								<Button type="submit" disabled={isSubmitting || !profileEmail}>
									{#if isSubmitting}
										<Loader2 class="size-4 animate-spin" />
									{/if}
									Continue
								</Button>
							</div>
						</form>
					</CardContent>
				</Card>
			{:else if currentStep.id === "server"}
				<!-- Server connection step (matches Dokploy's create-server.tsx) -->
				<Card class="bg-background flex flex-col gap-4">
					<CardContent class="flex flex-col pt-6">
						<form
							id="setup-server-form"
							class="grid w-full gap-4"
							onsubmit={(e) => { e.preventDefault(); handleServerSubmit(); }}
						>
							{#if stepErrors.server}
								<AlertBlock type="error">{stepErrors.server}</AlertBlock>
							{/if}
							{#if sshKeys.length === 0}
								<AlertBlock type="warning">
									No SSH keys found. You can add one later in Settings > SSH Keys.
								</AlertBlock>
							{/if}

							<div class="flex flex-col gap-2">
								<Label for="server-name">Name</Label>
								<Input id="server-name" placeholder="My Server" bind:value={serverName} required />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="server-description">Description</Label>
								<Textarea id="server-description" placeholder="This server is for..." class="resize-none" bind:value={serverDescription} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="server-ssh-key">SSH Key</Label>
								<select
									id="server-ssh-key"
									class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
									bind:value={serverSshKeyId}
								>
									<option value="" disabled selected>Select a SSH Key</option>
									{#each sshKeys as key (key.id)}
										<option value={key.id}>{key.name}</option>
									{/each}
								</select>
							</div>
							<div class="grid grid-cols-2 gap-4">
								<div class="flex flex-col gap-2">
									<Label for="server-ip">IP Address</Label>
									<Input id="server-ip" placeholder="192.168.1.100" bind:value={serverIpAddress} required />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="server-port">Port</Label>
									<Input id="server-port" placeholder="22" bind:value={serverPort} />
								</div>
							</div>
							<div class="flex flex-col gap-2">
								<Label for="server-username">Username</Label>
								<Input id="server-username" placeholder="root" bind:value={serverUsername} />
							</div>
							<div class="flex justify-end">
								<Button type="submit" form="setup-server-form" disabled={isSubmitting || !serverIpAddress}>
									{#if isSubmitting}
										<Loader2 class="size-4 animate-spin" />
									{/if}
									Create
								</Button>
							</div>
						</form>
					</CardContent>
				</Card>
			{:else if currentStep.id === "setup"}
				<!-- Setup server step (matches Dokploy's setup.tsx) -->
				<Card class="bg-background">
					<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
						<div class="flex flex-row gap-2 justify-between w-full max-sm:flex-col">
							<div class="flex flex-col gap-1">
								<CardTitle class="text-xl">Setup Server</CardTitle>
								<CardDescription>
									To setup a server, please click on the button below.
								</CardDescription>
							</div>
						</div>
					</CardHeader>
					<CardContent class="flex flex-col gap-4 min-h-[25vh] items-center">
						<div class="flex flex-col gap-4 items-center h-full max-w-xl mx-auto min-h-[25vh] justify-center">
							<span class="text-sm text-muted-foreground text-center">
								When your server is ready, you can proceed to the verification step
								to check if everything is configured correctly.
							</span>
							<div class="flex flex-row gap-2">
								<Button variant="outline" onclick={() => push("/dashboard/settings/server")}>
									<Settings class="size-4" />
									Setup Server
								</Button>
							</div>
						</div>
					</CardContent>
				</Card>
			{:else if currentStep.id === "verify"}
				<!-- Verify server step (matches Dokploy's verify.tsx) -->
				<Card class="bg-background">
					<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
						<div class="flex flex-col gap-1">
							<div class="flex items-center gap-2">
								<Server class="size-5" />
								<CardTitle class="text-xl">Setup Validation</CardTitle>
							</div>
							<CardDescription>
								Check if your server is ready for deployment
							</CardDescription>
						</div>
					</CardHeader>
					<CardContent class="flex flex-col gap-4 min-h-[25vh]">
						{#if serversQuery.isLoading}
							<div class="flex items-center justify-center text-muted-foreground py-4">
								<Loader2 class="mr-2 h-4 w-4 animate-spin" />
								<span>Checking server configuration</span>
							</div>
						{:else if servers.length === 0}
							<div class="flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground py-10">
								<Server class="size-8 opacity-40" />
								<span>No servers configured yet. Go back to add one.</span>
							</div>
						{:else}
							<div class="grid w-full gap-4">
								<div class="border rounded-lg p-4">
									<h3 class="text-lg font-semibold mb-1">Status</h3>
									<p class="text-sm text-muted-foreground mb-4">
										Shows the server configuration status
									</p>
									<div class="grid gap-2.5">
										<div class="flex items-center gap-2 text-sm">
											<CheckCircle2 class="size-4 text-muted-foreground" />
											<span>Docker Installed</span>
											<Badge variant="outline" class="ml-auto">Pending</Badge>
										</div>
										<div class="flex items-center gap-2 text-sm">
											<CheckCircle2 class="size-4 text-muted-foreground" />
											<span>Docker Swarm Initialized</span>
											<Badge variant="outline" class="ml-auto">Pending</Badge>
										</div>
										<div class="flex items-center gap-2 text-sm">
											<CheckCircle2 class="size-4 text-muted-foreground" />
											<span>Network Created</span>
											<Badge variant="outline" class="ml-auto">Pending</Badge>
										</div>
										<div class="flex items-center gap-2 text-sm">
											<CheckCircle2 class="size-4 text-muted-foreground" />
											<span>Main Directory Created</span>
											<Badge variant="outline" class="ml-auto">Pending</Badge>
										</div>
									</div>
								</div>
							</div>
						{/if}
					</CardContent>
				</Card>
			{:else if currentStep.id === "complete"}
				<!-- Complete step (matches Dokploy's complete step feature grid exactly) -->
				<div class="flex flex-col gap-6">
					<div class="flex flex-col gap-2">
						<h2 class="text-lg font-semibold">You're All Set!</h2>
						<p class="text-muted-foreground">
							Did you know you can deploy any number of applications that your server can handle?
						</p>
						<p class="text-muted-foreground">
							Here are some of the things you can do with Oxploy:
						</p>
					</div>

					<div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-6">
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Database class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Scalable Deployments</h3>
							<p class="text-sm text-muted-foreground">Deploy and scale your applications effortlessly to handle any workload.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Shield class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Automated Backups</h3>
							<p class="text-sm text-muted-foreground">Protect your data with automatic backups.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Puzzle class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Open Source Templates</h3>
							<p class="text-sm text-muted-foreground">Big list of common open source templates in one-click.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Globe class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Custom Domains</h3>
							<p class="text-sm text-muted-foreground">Link your own domains to your applications for a professional presence.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><GitMerge class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">CI/CD Integration</h3>
							<p class="text-sm text-muted-foreground">Implement continuous integration and deployment workflows.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Database class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Database Management</h3>
							<p class="text-sm text-muted-foreground">Efficiently manage your databases with intuitive tools.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Users class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Team Collaboration</h3>
							<p class="text-sm text-muted-foreground">Collaborate with your team on shared projects with customizable permissions.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><Plug class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">API Access</h3>
							<p class="text-sm text-muted-foreground">Integrate and manage your applications via robust and well-documented APIs.</p>
						</div>
						<div class="flex flex-col items-start p-4 bg-card rounded-lg shadow-md hover:shadow-lg transition-shadow">
							<div class="text-3xl mb-2"><BookOpen class="size-6 text-primary" /></div>
							<h3 class="text-lg font-medium mb-1">Multi-language Support</h3>
							<p class="text-sm text-muted-foreground">Deploy applications in multiple programming languages to suit your needs.</p>
						</div>
					</div>

					<div class="flex flex-col gap-2 mt-4">
						<span class="text-base text-primary">
							Need Help? We are here to help you.
						</span>
						<span class="text-sm text-muted-foreground">
							Check out the documentation or visit the GitHub repository.
						</span>
						<div class="flex flex-row gap-4">
							<Button
								class="rounded-full w-fit"
								onclick={() => { window.open("https://github.com/oxploy/oxploy", "_blank"); }}
							>
								GitHub
							</Button>
							<Button
								class="rounded-full w-fit"
								variant="outline"
								onclick={() => { window.open("https://docs.oxploy.com", "_blank"); }}
							>
								<BookOpen size={16} />
								Docs
							</Button>
						</div>
					</div>
				</div>
			{/if}
		</div>

		<!--
		  Visual parity: matches Dokploy's DialogFooter exactly.
		  Same "flex items-center justify-between w-full" layout,
		  same "Skip for now" secondary button (hidden on last step),
		  same "flex items-center gap-2 w-full justify-end" with Back/Next buttons.
		-->
		<DialogFooter>
			<div class="flex items-center justify-between w-full">
				{#if !isLast}
					<Button variant="secondary" onclick={skipWizard}>
						Skip for now
					</Button>
				{/if}

				<div class="flex items-center gap-2 w-full justify-end">
					<Button onclick={goPrev} disabled={isFirst} variant="secondary">
						Back
					</Button>
					<Button onclick={goNext}>
						{isLast ? "Complete" : "Next"}
					</Button>
				</div>
			</div>
		</DialogFooter>
	</DialogContent>
</Dialog>
