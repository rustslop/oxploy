<script lang="ts">
	import {
		GitBranch,
		Container,
		UploadCloud,
		Save,
		ExternalLink,
		Search,
		ChevronDown,
		Settings,
		Copy,
		Check,
	} from "lucide-svelte";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import { push } from "svelte-spa-router";
	import { applicationsApi } from "$lib/api/client";

	type Props = {
		application: Record<string, any>;
		onUpdate: () => void;
	};

	let { application, onUpdate }: Props = $props();

	let activeTab = $state(application?.source_type || "github");
	let saved = $state(false);

	// GitHub/GitLab/Bitbucket/Gitea form state
	let selectedProvider = $state("");
	let repoSearch = $state("");
	let branchSearch = $state("");
	let selectedRepo = $state("");
	let selectedBranch = $state(application?.branch || "");
	let buildPath = $state("/");
	let enableSubmodules = $state(false);

	// Git form state
	let gitUrl = $state(application?.repo_url || "");
	let gitBranch = $state(application?.branch || "");

	// Docker form state
	let dockerImage = $state(application?.docker_image || "");
	let registryUrl = $state(application?.registry_url || "");
	let registryUser = $state("");
	let registryPass = $state("");

	const tabs = [
		{ id: "github", label: "GitHub", icon: "github" },
		{ id: "gitlab", label: "GitLab", icon: "gitlab" },
		{ id: "bitbucket", label: "Bitbucket", icon: "bitbucket" },
		{ id: "gitea", label: "Gitea", icon: "gitea" },
		{ id: "git", label: "Git", icon: "git" },
		{ id: "docker", label: "Docker", icon: "docker" },
		{ id: "upload", label: "Upload", icon: "upload" },
	];

	function getProviderIcon(icon: string) {
		switch (icon) {
			case "github":
				return `<svg viewBox="0 0 24 24" fill="currentColor" class="size-4"><path d="M12 0C5.37 0 0 5.37 0 12c0 5.31 3.435 9.795 8.205 11.385.6.105.825-.255.825-.57 0-.285-.015-1.23-.015-2.235-3.015.555-3.795-.735-4.035-1.41-.135-.345-.72-1.41-1.23-1.695-.42-.225-1.02-.78-.015-.795.945-.015 1.62.87 1.845 1.23 1.08 1.815 2.805 1.305 3.495.99.105-.78.42-1.305.765-1.605-2.67-.3-5.46-1.335-5.46-5.925 0-1.305.465-2.385 1.23-3.225-.12-.3-.54-1.53.12-3.18 0 0 1.005-.315 3.3 1.23.96-.27 1.98-.405 3-.405s2.04.135 3 .405c2.295-1.56 3.3-1.23 3.3-1.23.66 1.65.24 2.88.12 3.18.765.84 1.23 1.905 1.23 3.225 0 4.605-2.805 5.625-5.475 5.925.435.375.81 1.095.81 2.22 0 1.605-.015 2.895-.015 3.3 0 .315.225.69.825.57A12.02 12.02 0 0024 12c0-6.63-5.37-12-12-12z"/></svg>`;
			case "gitlab":
				return `<svg viewBox="0 0 24 24" class="size-4"><path fill="#e24329" d="M12 21.35l-3.65-11.23h7.3L12 21.35z"/><path fill="#fc6d26" d="M12 21.35l-3.65-11.23H4.18L12 21.35z"/><path fill="#fca326" d="M4.18 10.12L2.35 15.7c-.17.51 0 1.08.47 1.4L12 21.35 4.18 10.12z"/><path fill="#e24329" d="M4.18 10.12h4.17L6.51 3.55c-.16-.5-.87-.5-1.03 0L4.18 10.12z"/><path fill="#fc6d26" d="M12 21.35l3.65-11.23h4.17L12 21.35z"/><path fill="#fca326" d="M19.82 10.12l1.83 5.58c.17.51 0 1.08-.47 1.4L12 21.35l7.82-11.23z"/><path fill="#e24329" d="M19.82 10.12h-4.17l1.84-6.57c.16-.5.87-.5 1.03 0l1.3 6.57z"/></svg>`;
			case "bitbucket":
				return `<svg viewBox="0 0 24 24" class="size-4"><path fill="#2684FF" d="M1.63.49a.63.63 0 00-.63.73l2.87 17.56a.86.86 0 00.84.71h13.73a.63.63 0 00.63-.53L21.79 1.22a.63.63 0 00-.63-.73H1.63z"/><path fill="url(#bitbucket-gradient)" d="M14.63 9.5H9.37l-.94 5.22h7.14L14.63 9.5z"/></svg>`;
			case "gitea":
				return `<svg viewBox="0 0 24 24" class="size-4"><circle cx="12" cy="12" r="10" fill="#609926"/></svg>`;
			default:
				return "";
		}
	}

	async function saveSource() {
		try {
			const updateData: Record<string, any> = {
				source_type: activeTab,
			};
			if (activeTab === "git") {
				updateData.repo_url = gitUrl;
				updateData.branch = gitBranch;
			} else if (activeTab === "docker") {
				updateData.docker_image = dockerImage;
				updateData.registry_url = registryUrl;
			} else {
				if (selectedRepo) updateData.repo_url = selectedRepo;
				if (selectedBranch || gitBranch) updateData.branch = selectedBranch || gitBranch;
			}
			await applicationsApi.update(application.id, updateData);
			saved = true;
			setTimeout(() => (saved = false), 2000);
			onUpdate();
		} catch (e) {
			console.error("Failed to save source", e);
		}
	}
</script>

<div class="space-y-4">
	<!-- Source type tabs -->
	<div class="flex border-b gap-0">
		{#each tabs as tab}
			<button
				class="inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium border-b-2 transition-colors {activeTab === tab.id
					? 'border-primary text-primary'
					: 'border-transparent text-muted-foreground hover:text-foreground'}"
				onclick={() => (activeTab = tab.id)}
			>
				{#if tab.icon === "git"}
					<GitBranch class="size-4" />
				{:else if tab.icon === "docker"}
					<Container class="size-4" />
				{:else if tab.icon === "upload"}
					<UploadCloud class="size-4" />
				{:else}
					{@html getProviderIcon(tab.icon)}
				{/if}
				{tab.label}
			</button>
		{/each}
	</div>

	<!-- GitHub / GitLab / Bitbucket / Gitea provider form -->
	{#if ["github", "gitlab", "bitbucket", "gitea"].includes(activeTab)}
		<div class="space-y-4 pt-2">
			<div>
				<Label class="text-sm mb-1.5 block">Account</Label>
				<div class="flex gap-2">
					<Input
						placeholder="Select provider account..."
						value={selectedProvider}
						onchange={(e: Event) => {
							selectedProvider = (e.target as HTMLInputElement).value;
							selectedRepo = "";
							selectedBranch = "";
						}}
						class="flex-1"
					/>
					<Button
						variant="outline"
						size="sm"
						onclick={() => push("/dashboard/settings/git-providers")}
					>
						<Settings class="size-4" />
					</Button>
				</div>
				<p class="text-xs text-muted-foreground mt-1">
					Configure accounts in <a href="/dashboard/settings/git-providers" class="text-primary hover:underline">Git Providers settings</a>
				</p>
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Repository</Label>
				<Input
					placeholder="Search repository..."
					value={selectedRepo || repoSearch}
					oninput={(e: Event) => {
						repoSearch = (e.target as HTMLInputElement).value;
						if (!repoSearch) selectedRepo = "";
					}}
				/>
				{#if repoSearch && !selectedRepo}
					<div class="border rounded-md mt-1 max-h-48 overflow-auto">
						<button
							class="w-full px-3 py-2 text-left text-sm hover:bg-accent flex justify-between"
							onclick={() => {
								selectedRepo = `owner/${repoSearch}`;
								repoSearch = "";
							}}
						>
							<span>{repoSearch}</span>
							<span class="text-xs text-muted-foreground">owner/{repoSearch}</span>
						</button>
					</div>
				{/if}
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Branch</Label>
				<Input
					placeholder="Select branch..."
					value={selectedBranch || branchSearch}
					oninput={(e: Event) => {
						branchSearch = (e.target as HTMLInputElement).value;
						if (!branchSearch) selectedBranch = "";
					}}
				/>
				{#if branchSearch && !selectedBranch && selectedRepo}
					<div class="border rounded-md mt-1 max-h-48 overflow-auto">
						<button
							class="w-full px-3 py-2 text-left text-sm hover:bg-accent"
							onclick={() => {
								selectedBranch = branchSearch;
								branchSearch = "";
							}}
						>
							{branchSearch}
						</button>
						<button
							class="w-full px-3 py-2 text-left text-sm hover:bg-accent"
							onclick={() => {
								selectedBranch = "main";
								branchSearch = "";
							}}
						>
							main
						</button>
					</div>
				{/if}
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Build Path</Label>
				<Input placeholder="/" bind:value={buildPath} />
			</div>

			<div class="flex items-center gap-2">
				<input
					type="checkbox"
					id="submodules"
					bind:checked={enableSubmodules}
					class="rounded border-gray-300"
				/>
				<Label for="submodules" class="text-sm font-normal">Enable Submodules</Label>
			</div>

			<Button onclick={saveSource} disabled={!selectedRepo} class="w-full">
				<Save class="size-4 mr-2" />
				Save {activeTab} Source
			</Button>
		</div>

	<!-- Plain Git provider -->
	{:else if activeTab === "git"}
		<div class="space-y-4 pt-2">
			<div>
				<Label class="text-sm mb-1.5 block">Repository URL</Label>
				<Input
					placeholder="https://github.com/owner/repo.git"
					bind:value={gitUrl}
				/>
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Branch</Label>
				<Input placeholder="main" bind:value={gitBranch} />
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Build Path</Label>
				<Input placeholder="/" value="/" />
			</div>

			<Button onclick={saveSource} disabled={!gitUrl} class="w-full">
				<Save class="size-4 mr-2" />
				Save Git Source
			</Button>
		</div>

	<!-- Docker provider -->
	{:else if activeTab === "docker"}
		<div class="space-y-4 pt-2">
			<div>
				<Label class="text-sm mb-1.5 block">Docker Image</Label>
				<Input
					placeholder="nginx:latest"
					bind:value={dockerImage}
				/>
			</div>

			<div>
				<Label class="text-sm mb-1.5 block">Registry URL</Label>
				<Input
					placeholder="registry.example.com (optional)"
					bind:value={registryUrl}
				/>
			</div>

			<div class="grid grid-cols-2 gap-3">
				<div>
					<Label class="text-sm mb-1.5 block">Username</Label>
					<Input placeholder="Optional" bind:value={registryUser} />
				</div>
				<div>
					<Label class="text-sm mb-1.5 block">Password</Label>
					<Input type="password" placeholder="Optional" bind:value={registryPass} />
				</div>
			</div>

			<Button onclick={saveSource} disabled={!dockerImage} class="w-full">
				<Save class="size-4 mr-2" />
				Save Docker Source
			</Button>
		</div>

	<!-- Upload -->
	{:else}
		<div class="pt-2">
			<div
				class="border-2 border-dashed rounded-lg p-12 text-center hover:border-primary/50 transition-colors cursor-pointer"
				onclick={() => {
					const input = document.createElement("input");
					input.type = "file";
					input.accept = ".zip,.tar.gz,.tgz";
					input.onchange = () => {
						console.log("File selected");
					};
					input.click();
				}}
			>
				<UploadCloud class="size-10 mx-auto text-muted-foreground mb-3" />
				<p class="text-sm font-medium">Drag and drop or click to upload</p>
				<p class="text-xs text-muted-foreground mt-1">Supports .zip, .tar.gz, .tgz</p>
			</div>
		</div>
	{/if}

	{#if saved}
		<div class="flex items-center gap-2 text-sm text-green-600">
			<Check class="size-4" />
			Source configuration saved
		</div>
	{/if}
</div>
