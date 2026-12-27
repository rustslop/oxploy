<script lang="ts">
	import {
		GitBranch as GitBranchIcon,
		Container,
		UploadCloud,
		Save,
		ExternalLink,
		Search,
		ChevronDown,
		Settings,
		Copy,
		Check,
		Loader2,
	} from "lucide-svelte";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import { push } from "svelte-spa-router";
	import {
		applicationsApi,
		gitProvidersApi,
		gitSourceApi,
		azureApi,
		type GitProvider,
		type GitRepository,
		type GitBranch,
	} from "$lib/api/client";

	type Props = {
		application: Record<string, any>;
		onUpdate: () => void;
	};

	let { application, onUpdate }: Props = $props();

	let activeTab = $state(application?.source_type || "github");
	let saved = $state(false);
	let saving = $state(false);
	let saveError = $state<string | null>(null);

	// GitHub/GitLab/Bitbucket/Gitea form state
	let providers = $state<GitProvider[]>([]);
	let providersLoading = $state(false);
	let selectedProviderId = $state("");
	let repositories = $state<GitRepository[]>([]);
	let repositoriesLoading = $state(false);
	let repoSearch = $state("");
	let showRepoDropdown = $state(false);
	let selectedRepo = $state("");
	let selectedRepoFullName = $state("");
	let selectedRepoUrl = $state("");
	let selectedRepoDefaultBranch = $state<string | null>(null);
	let branches = $state<GitBranch[]>([]);
	let branchesLoading = $state(false);
	let branchSearch = $state("");
	let showBranchDropdown = $state(false);
	let selectedBranch = $state(application?.branch || "");
	let buildPath = $state(application?.build_path || "/");
	let enableSubmodules = $state(application?.enable_submodules || false);

	// Git form state
	let gitUrl = $state(application?.repo_url || "");
	let gitBranch = $state(application?.branch || "");

	// Docker form state
	let uploadFile = $state<File | null>(null);
	let dockerImage = $state(application?.docker_image || "");
	let registryUrl = $state(application?.registry_url || "");
	let registryUser = $state("");
	let registryPass = $state("");

	// Derived: provider type from active tab
	let providerType = $derived(
		activeTab === "github" ? "github"
		: activeTab === "gitlab" ? "gitlab"
		: activeTab === "bitbucket" ? "bitbucket"
		: activeTab === "gitea" ? "gitea"
		: activeTab === "azure" ? "azure"
		: ""
	);

	// Load providers when tab changes to a git provider type
	$effect(() => {
		if (providerType) {
			loadProviders();
		}
	});

	// Filter repositories by search
	let filteredRepositories = $derived(() => {
		if (!repoSearch.trim()) return repositories;
		const q = repoSearch.toLowerCase();
		return repositories.filter(
			(r) =>
				r.full_name.toLowerCase().includes(q) ||
				r.name.toLowerCase().includes(q)
		);
	});

	// Filter branches by search
	let filteredBranches = $derived(() => {
		if (!branchSearch.trim()) return branches;
		const q = branchSearch.toLowerCase();
		return branches.filter((b) => b.name.toLowerCase().includes(q));
	});

	const tabs = [
		{ id: "github", label: "GitHub", icon: "github" },
		{ id: "gitlab", label: "GitLab", icon: "gitlab" },
		{ id: "bitbucket", label: "Bitbucket", icon: "bitbucket" },
		{ id: "gitea", label: "Gitea", icon: "gitea" },
		{ id: "azure", label: "Azure DevOps", icon: "azure" },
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
			case "azure":
				return `<svg viewBox="0 0 24 24" class="size-4"><rect x="3" y="3" width="18" height="18" rx="3" fill="#0078d4"/></svg>`;
			default:
				return "";
		}
	}

	async function loadProviders() {
		if (!providerType) return;
		providersLoading = true;
		try {
			providers = await gitProvidersApi.listByType(providerType);
			// Auto-select the first provider if only one exists
			if (providers.length === 1 && !selectedProviderId) {
				selectedProviderId = providers[0].id;
				if (providerType === "azure") void loadRepositories();
			}
		} catch (e) {
			console.error("Failed to load providers", e);
			providers = [];
		} finally {
			providersLoading = false;
		}
	}

	async function loadRepositories() {
		if (!providerType) return;
		repositoriesLoading = true;
		repositories = [];
		try {
			// J-8: GET /{github,gitlab,gitea,bitbucket}/repositories — the old
			// /git-providers/{id}/{type}/repositories route never existed.
			repositories =
				providerType === "azure"
					? (await azureApi.repositories(selectedProviderId)).map((r) => ({
							name: r.name,
							full_name: r.full_name,
							url: "",
							private: null,
							default_branch: r.default_branch,
						}))
					: await gitSourceApi.getRepositories(providerType);
		} catch (e) {
			console.error("Failed to load repositories", e);
			repositories = [];
		} finally {
			repositoriesLoading = false;
		}
	}

	async function loadBranches(providerId: string, repoFullName: string) {
		if (!providerType || !providerId || !repoFullName) return;
		// J-8: GitHub has no branches route — its repository payload carries
		// default_branch, which we offer as the (only) choice. The other
		// three providers use GET /{type}/{providerId}/branches?repo=…
		if (providerType === "github") {
			branches = selectedRepoDefaultBranch ? [{ name: selectedRepoDefaultBranch }] : [];
			return;
		}
		branchesLoading = true;
		branches = [];
		try {
			branches =
				providerType === "azure"
					? await azureApi.branches(providerId, repoFullName)
					: await gitSourceApi.getBranches(providerId, providerType, repoFullName);
		} catch (e) {
			console.error("Failed to load branches", e);
			branches = [];
		} finally {
			branchesLoading = false;
		}
	}

	function handleProviderSelect(providerId: string) {
		selectedProviderId = providerId;
		selectedRepo = "";
		selectedRepoFullName = "";
		selectedRepoUrl = "";
		selectedRepoDefaultBranch = null;
		selectedBranch = "";
		repositories = [];
		branches = [];
		repoSearch = "";
		branchSearch = "";
		showRepoDropdown = false;
		showBranchDropdown = false;
		loadRepositories();
	}

	function handleRepoSelect(repo: GitRepository) {
		selectedRepo = repo.name;
		selectedRepoFullName = repo.full_name;
		selectedRepoUrl = repo.url;
		selectedRepoDefaultBranch = repo.default_branch;
		repoSearch = "";
		showRepoDropdown = false;
		selectedBranch = "";
		branches = [];
		branchSearch = "";
		loadBranches(selectedProviderId, repo.full_name);
	}

	function handleBranchSelect(branchName: string) {
		selectedBranch = branchName;
		branchSearch = "";
		showBranchDropdown = false;
	}

	async function saveSource() {
		saving = true;
		saveError = null;
		try {
			if (activeTab === "upload") {
				if (!uploadFile) throw new Error("Choose a zip archive to upload");
				await applicationsApi.upload(application.id, uploadFile);
			} else if (activeTab === "git") {
				// J-9: the only BE save route for git sources is
				// POST /applications/{id}/save-git-provider (the old
				// PUT /applications/{id}/source/git never existed).
				await gitSourceApi.saveGitProvider(application.id, {
					custom_git_url: gitUrl,
					custom_git_branch: gitBranch || null,
					custom_git_build_path: buildPath || "/",
				});
			} else if (activeTab === "docker") {
				await gitSourceApi.saveDocker(application.id, {
					docker_image: dockerImage,
					registry_url: registryUrl || null,
					username: registryUser || null,
					password: registryPass || null,
				});
			} else if (providerType === "azure" && selectedProviderId) {
				const account = await azureApi.account(selectedProviderId);
				const [project, ...rest] = selectedRepoFullName.split("/");
				await azureApi.saveProvider(application.id, {
					azure_devops_id: account.azure_devops_id,
					azure_project: project,
					azure_repository: rest.join("/"),
					azure_branch: selectedBranch,
					azure_build_path: buildPath || "/",
					enable_submodules: enableSubmodules,
				});
			} else if (providerType && selectedProviderId) {
				// J-9: save via save-git-provider with the custom_git_* fields
				// from BE SaveGitProviderRequest (the per-provider
				// PUT /applications/{id}/source/{type} routes never existed).
				await gitSourceApi.saveGitProvider(application.id, {
					custom_git_url: selectedRepoUrl || selectedRepoFullName,
					custom_git_branch: selectedBranch || null,
					custom_git_build_path: buildPath || "/",
					enable_submodules: enableSubmodules,
				});
			} else {
				// Fallback: use the generic update endpoint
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
					if (selectedRepoFullName) updateData.repo_url = selectedRepoFullName;
					if (selectedBranch) updateData.branch = selectedBranch;
				}
				await applicationsApi.update(application.id, updateData);
			}
			saved = true;
			setTimeout(() => (saved = false), 2000);
			onUpdate();
		} catch (e) {
			// J-9/J-6: never swallow save failures — surface them inline.
			saveError = e instanceof Error ? e.message : "Failed to save source";
			console.error("Failed to save source", e);
		} finally {
			saving = false;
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
				onclick={() => {
					activeTab = tab.id;
					selectedRepo = "";
					selectedRepoFullName = "";
					selectedRepoUrl = "";
					selectedRepoDefaultBranch = null;
					selectedBranch = "";
					repositories = [];
					branches = [];
					repoSearch = "";
					branchSearch = "";
					showRepoDropdown = false;
					showBranchDropdown = false;
					saveError = null;
				}}
			>
				{#if tab.icon === "git"}
					<GitBranchIcon class="size-4" />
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
	{#if providerType}
		<div class="space-y-4 pt-2">
			<div>
				<Label class="text-sm mb-1.5 block">Account</Label>
				<div class="flex gap-2">
					<div class="relative flex-1">
						<select
							class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring appearance-none pr-8"
							value={selectedProviderId}
							onchange={(e: Event) => {
								handleProviderSelect((e.target as HTMLSelectElement).value);
							}}
							disabled={providersLoading}
						>
							<option value="" disabled>Select provider account...</option>
							{#each providers as provider (provider.id)}
								<option value={provider.id}>{provider.name}</option>
							{/each}
						</select>
						<ChevronDown class="absolute right-2 top-1/2 -translate-y-1/2 size-4 text-muted-foreground pointer-events-none" />
					</div>
					<Button
						variant="outline"
						size="sm"
						onclick={() => push("/dashboard/settings/git-providers")}
					>
						<Settings class="size-4" />
					</Button>
				</div>
				{#if providersLoading}
					<p class="text-xs text-muted-foreground mt-1 flex items-center gap-1">
						<Loader2 class="size-3 animate-spin" />
						Loading accounts...
					</p>
				{:else if providers.length === 0}
					<p class="text-xs text-muted-foreground mt-1">
						No {activeTab} accounts configured. Add one in
						<a href="/dashboard/settings/git-providers" class="text-primary hover:underline">Git Providers settings</a>.
					</p>
				{/if}
			</div>

			<div class="relative">
				<Label class="text-sm mb-1.5 block">Repository</Label>
				<div class="relative">
					<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
					<Input
						placeholder="Search repository..."
						class="pl-9"
						value={selectedRepoFullName || repoSearch}
						onfocus={() => {
							if (selectedProviderId) showRepoDropdown = true;
						}}
						oninput={(e: Event) => {
							repoSearch = (e.target as HTMLInputElement).value;
							showRepoDropdown = true;
						}}
						disabled={!selectedProviderId || repositoriesLoading}
					/>
					{#if repositoriesLoading}
						<Loader2 class="absolute right-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground animate-spin" />
					{/if}
				</div>
				{#if showRepoDropdown && selectedProviderId}
					<div class="border rounded-md mt-1 max-h-48 overflow-auto bg-background z-10 shadow-md">
						{#if filteredRepositories().length === 0}
							<div class="px-3 py-4 text-center text-sm text-muted-foreground">
								{#if repositoriesLoading}
									<Loader2 class="size-4 animate-spin mx-auto" />
								{:else}
									{#if repoSearch}
										No repositories matching "{repoSearch}"
									{:else}
										No repositories found
									{/if}
								{/if}
							</div>
						{:else}
							{#each filteredRepositories() as repo (repo.full_name)}
								<button
									class="w-full px-3 py-2 text-left text-sm hover:bg-accent flex justify-between items-center {selectedRepoFullName === repo.full_name ? 'bg-accent' : ''}"
									onclick={() => handleRepoSelect(repo)}
								>
									<div class="flex items-center gap-2 min-w-0">
										<span class="truncate font-medium">{repo.full_name}</span>
										{#if repo.private}
											<Badge variant="outline" class="text-xs shrink-0">Private</Badge>
										{/if}
									</div>
									{#if selectedRepoFullName === repo.full_name}
										<Check class="size-4 text-primary shrink-0" />
									{/if}
								</button>
							{/each}
						{/if}
					</div>
				{/if}
			</div>

			<div class="relative">
				<Label class="text-sm mb-1.5 block">Branch</Label>
				<div class="relative">
					<GitBranchIcon class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
					<Input
						placeholder="Select branch..."
						class="pl-9"
						value={selectedBranch || branchSearch}
						onfocus={() => {
							if (selectedRepoFullName) showBranchDropdown = true;
						}}
						oninput={(e: Event) => {
							branchSearch = (e.target as HTMLInputElement).value;
							showBranchDropdown = true;
						}}
						disabled={!selectedRepoFullName || branchesLoading}
					/>
					{#if branchesLoading}
						<Loader2 class="absolute right-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground animate-spin" />
					{/if}
				</div>
				{#if showBranchDropdown && selectedRepoFullName}
					<div class="border rounded-md mt-1 max-h-48 overflow-auto bg-background z-10 shadow-md">
						{#if filteredBranches().length === 0}
							<div class="px-3 py-4 text-center text-sm text-muted-foreground">
								{#if branchesLoading}
									<Loader2 class="size-4 animate-spin mx-auto" />
								{:else}
									{#if branchSearch}
										No branches matching "{branchSearch}"
									{:else}
										No branches found
									{/if}
								{/if}
							</div>
						{:else}
							{#each filteredBranches() as branch (branch.name)}
								<button
									class="w-full px-3 py-2 text-left text-sm hover:bg-accent flex justify-between items-center {selectedBranch === branch.name ? 'bg-accent' : ''}"
									onclick={() => handleBranchSelect(branch.name)}
								>
									<span class="font-mono">{branch.name}</span>
									{#if selectedBranch === branch.name}
										<Check class="size-4 text-primary shrink-0" />
									{/if}
								</button>
							{/each}
						{/if}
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

			<Button onclick={saveSource} disabled={!selectedRepoFullName || !selectedBranch || saving} class="w-full">
				{#if saving}
					<Loader2 class="size-4 mr-2 animate-spin" />
					Saving...
				{:else}
					<Save class="size-4 mr-2" />
					Save {activeTab.charAt(0).toUpperCase() + activeTab.slice(1)} Source
				{/if}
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

			<Button onclick={saveSource} disabled={!gitUrl || saving} class="w-full">
				{#if saving}
					<Loader2 class="size-4 mr-2 animate-spin" />
					Saving...
				{:else}
					<Save class="size-4 mr-2" />
					Save Git Source
				{/if}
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

			<Button onclick={saveSource} disabled={!dockerImage || saving} class="w-full">
				{#if saving}
					<Loader2 class="size-4 mr-2 animate-spin" />
					Saving...
				{:else}
					<Save class="size-4 mr-2" />
					Save Docker Source
				{/if}
			</Button>
		</div>

	<!-- Upload (SRC-006): POST /applications/{id}/upload deploys from the zip and makes it the source. -->
	{:else}
		<div class="space-y-4 pt-2">
			<div class="border-2 border-dashed rounded-lg p-8 text-center">
				<UploadCloud class="size-10 mx-auto text-muted-foreground mb-3" />
				<p class="text-sm font-medium">Upload a zip archive</p>
				<p class="text-xs text-muted-foreground mt-1 max-w-md mx-auto">The archive root is the build context. Uploading deploys it and makes the upload the source.</p>
				<input type="file" accept=".zip" class="mt-4 mx-auto block text-sm" onchange={(e: Event) => { uploadFile = (e.target as HTMLInputElement).files?.[0] ?? null; }} />
				{#if uploadFile}<p class="text-xs text-muted-foreground mt-2">{uploadFile.name}</p>{/if}
			</div>
			<Button onclick={saveSource} disabled={!uploadFile || saving} class="w-full">
				{#if saving}<Loader2 class="size-4 mr-2 animate-spin" />Uploading...{:else}<UploadCloud class="size-4 mr-2" />Upload and deploy{/if}
			</Button>
		</div>
	{/if}

	{#if saved}
		<div class="flex items-center gap-2 text-sm text-green-600">
			<Check class="size-4" />
			Source configuration saved
		</div>
	{/if}

	{#if saveError}
		<p class="flex items-center gap-2 text-sm text-red-600" role="alert">
			{saveError}
		</p>
	{/if}
</div>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<svelte:window onclick={() => { showRepoDropdown = false; showBranchDropdown = false; }} />
