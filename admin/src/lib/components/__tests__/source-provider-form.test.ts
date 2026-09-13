import { describe, it, expect } from "vitest";

// ---------------------------------------------------------------------------
// The SourceProviderForm.svelte component contains pure logic (tabs, icon
// mapping, validation conditions) that we extract and test here without
// rendering the Svelte component in jsdom.
// ---------------------------------------------------------------------------

// --- Extracted: tab definitions (mirrors the component's `tabs` array) ---
const tabs = [
	{ id: "github", label: "GitHub", icon: "github" },
	{ id: "gitlab", label: "GitLab", icon: "gitlab" },
	{ id: "bitbucket", label: "Bitbucket", icon: "bitbucket" },
	{ id: "gitea", label: "Gitea", icon: "gitea" },
	{ id: "git", label: "Git", icon: "git" },
	{ id: "docker", label: "Docker", icon: "docker" },
	{ id: "upload", label: "Upload", icon: "upload" },
];

// --- Extracted: getProviderIcon (mirrors the component's function) ---
function getProviderIcon(icon: string): string {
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

// --- Extracted: save-disabled conditions (mirrors component's `disabled={!selectedRepo}`, etc.) ---
const gitProviderTabs = ["github", "gitlab", "bitbucket", "gitea"];

function isSaveDisabled(
	activeTab: string,
	fields: {
		selectedRepo?: string;
		gitUrl?: string;
		dockerImage?: string;
	},
): boolean {
	if (gitProviderTabs.includes(activeTab)) {
		return !fields.selectedRepo;
	}
	if (activeTab === "git") {
		return !fields.gitUrl;
	}
	if (activeTab === "docker") {
		return !fields.dockerImage;
	}
	// upload tab has no save button
	return true;
}

// --- Extracted: buildData for saveSource (mirrors component's saveSource) ---
function buildSaveData(
	activeTab: string,
	fields: {
		selectedRepo?: string;
		selectedBranch?: string;
		gitBranch?: string;
		gitUrl?: string;
		dockerImage?: string;
		registryUrl?: string;
	},
): Record<string, unknown> {
	const data: Record<string, unknown> = { source_type: activeTab };

	if (activeTab === "git") {
		data.repo_url = fields.gitUrl;
		data.branch = fields.gitBranch;
	} else if (activeTab === "docker") {
		data.docker_image = fields.dockerImage;
		data.registry_url = fields.registryUrl;
	} else if (gitProviderTabs.includes(activeTab)) {
		if (fields.selectedRepo) data.repo_url = fields.selectedRepo;
		if (fields.selectedBranch || fields.gitBranch) data.branch = fields.selectedBranch || fields.gitBranch;
	}

	return data;
}

// --- Extracted: J-9 saveGitProvider body mapping (mirrors saveSource) ---
// Both the plain "git" tab and the four provider tabs now save through
// POST /applications/{id}/save-git-provider with the BE SaveGitProviderRequest
// fields (custom_git_url / custom_git_branch / custom_git_build_path /
// enable_submodules). The old PUT /applications/{id}/source/{type} routes
// never existed server-side.
function buildSaveGitProviderBody(
	activeTab: string,
	fields: {
		gitUrl?: string;
		gitBranch?: string;
		selectedRepoUrl?: string;
		selectedRepoFullName?: string;
		selectedBranch?: string;
		buildPath?: string;
		enableSubmodules?: boolean;
	},
): Record<string, unknown> | null {
	if (activeTab === "git") {
		return {
			custom_git_url: fields.gitUrl,
			custom_git_branch: fields.gitBranch || null,
			custom_git_build_path: fields.buildPath || "/",
		};
	}
	if (gitProviderTabs.includes(activeTab)) {
		return {
			custom_git_url: fields.selectedRepoUrl || fields.selectedRepoFullName,
			custom_git_branch: fields.selectedBranch || null,
			custom_git_build_path: fields.buildPath || "/",
			enable_submodules: fields.enableSubmodules ?? false,
		};
	}
	return null;
}

// ===========================================================================
// Tab definitions
// ===========================================================================
describe("SourceProviderForm tabs", () => {
	it("defines exactly 7 tabs", () => {
		expect(tabs).toHaveLength(7);
	});

	it("includes all expected tab ids", () => {
		const ids = tabs.map((t) => t.id);
		expect(ids).toContain("github");
		expect(ids).toContain("gitlab");
		expect(ids).toContain("bitbucket");
		expect(ids).toContain("gitea");
		expect(ids).toContain("git");
		expect(ids).toContain("docker");
		expect(ids).toContain("upload");
	});

	it("each tab has id, label, and icon", () => {
		for (const tab of tabs) {
			expect(tab).toHaveProperty("id");
			expect(tab).toHaveProperty("label");
			expect(tab).toHaveProperty("icon");
			expect(tab.id).toBe(tab.icon);
		}
	});
});

// ===========================================================================
// getProviderIcon
// ===========================================================================
describe("getProviderIcon", () => {
	it("returns an SVG string for github", () => {
		const result = getProviderIcon("github");
		expect(result).toContain("<svg");
		expect(result).toContain('viewBox="0 0 24 24"');
		expect(result).toContain("fill=\"currentColor\"");
	});

	it("returns an SVG string for gitlab", () => {
		const result = getProviderIcon("gitlab");
		expect(result).toContain("<svg");
		expect(result).toContain("#e24329");
		expect(result).toContain("#fc6d26");
	});

	it("returns an SVG string for bitbucket", () => {
		const result = getProviderIcon("bitbucket");
		expect(result).toContain("<svg");
		expect(result).toContain("#2684FF");
	});

	it("returns an SVG string for gitea", () => {
		const result = getProviderIcon("gitea");
		expect(result).toContain("<svg");
		expect(result).toContain("#609926");
		expect(result).toContain("<circle");
	});

	it("returns empty string for unknown icon", () => {
		expect(getProviderIcon("unknown")).toBe("");
		expect(getProviderIcon("")).toBe("");
	});

	it("returns empty string for git (uses lucide component, not custom SVG)", () => {
		expect(getProviderIcon("git")).toBe("");
	});

	it("returns empty string for docker (uses lucide component, not custom SVG)", () => {
		expect(getProviderIcon("docker")).toBe("");
	});

	it("each provider SVG has the size-4 class", () => {
		for (const id of ["github", "gitlab", "bitbucket", "gitea"]) {
			expect(getProviderIcon(id)).toContain('class="size-4"');
		}
	});
});

// ===========================================================================
// Save-disabled validation
// ===========================================================================
describe("isSaveDisabled", () => {
	it("git provider tabs are disabled when selectedRepo is empty", () => {
		for (const tabId of gitProviderTabs) {
			expect(isSaveDisabled(tabId, { selectedRepo: "" })).toBe(true);
			expect(isSaveDisabled(tabId, {})).toBe(true);
		}
	});

	it("git provider tabs are enabled when selectedRepo is set", () => {
		for (const tabId of gitProviderTabs) {
			expect(isSaveDisabled(tabId, { selectedRepo: "owner/repo" })).toBe(false);
		}
	});

	it("git tab is disabled when gitUrl is empty", () => {
		expect(isSaveDisabled("git", { gitUrl: "" })).toBe(true);
		expect(isSaveDisabled("git", {})).toBe(true);
	});

	it("git tab is enabled when gitUrl is set", () => {
		expect(isSaveDisabled("git", { gitUrl: "https://github.com/owner/repo.git" })).toBe(false);
	});

	it("docker tab is disabled when dockerImage is empty", () => {
		expect(isSaveDisabled("docker", { dockerImage: "" })).toBe(true);
		expect(isSaveDisabled("docker", {})).toBe(true);
	});

	it("docker tab is enabled when dockerImage is set", () => {
		expect(isSaveDisabled("docker", { dockerImage: "nginx:latest" })).toBe(false);
	});

	it("upload tab is always disabled (no save button)", () => {
		expect(isSaveDisabled("upload", {})).toBe(true);
	});
});

// ===========================================================================
// buildSaveData
// ===========================================================================
describe("buildSaveData", () => {
	it("sets source_type for all tabs", () => {
		for (const tab of tabs) {
			const data = buildSaveData(tab.id, {});
			expect(data.source_type).toBe(tab.id);
		}
	});

	it("git tab includes repo_url and branch", () => {
		const data = buildSaveData("git", {
			gitUrl: "https://github.com/owner/repo.git",
			gitBranch: "main",
		});
		expect(data.repo_url).toBe("https://github.com/owner/repo.git");
		expect(data.branch).toBe("main");
		expect(data.docker_image).toBeUndefined();
	});

	it("docker tab includes docker_image and registry_url", () => {
		const data = buildSaveData("docker", {
			dockerImage: "nginx:latest",
			registryUrl: "registry.example.com",
		});
		expect(data.docker_image).toBe("nginx:latest");
		expect(data.registry_url).toBe("registry.example.com");
		expect(data.repo_url).toBeUndefined();
	});

	it("git provider tab includes repo_url from selectedRepo", () => {
		const data = buildSaveData("github", {
			selectedRepo: "owner/my-repo",
			selectedBranch: "develop",
		});
		expect(data.repo_url).toBe("owner/my-repo");
		expect(data.branch).toBe("develop");
	});

	it("git provider tab falls back to gitBranch when selectedBranch is empty", () => {
		const data = buildSaveData("gitlab", {
			selectedRepo: "org/project",
			gitBranch: "main",
		});
		expect(data.branch).toBe("main");
	});

	it("git provider tab omits repo_url when selectedRepo is empty", () => {
		const data = buildSaveData("bitbucket", {
			selectedBranch: "develop",
		});
		expect(data.repo_url).toBeUndefined();
		expect(data.branch).toBe("develop");
	});

	it("upload tab only sets source_type", () => {
		const data = buildSaveData("upload", {});
		expect(Object.keys(data)).toEqual(["source_type"]);
	});
});

// ===========================================================================
// buildSaveGitProviderBody (J-9: saves go through save-git-provider)
// ===========================================================================
describe("buildSaveGitProviderBody", () => {
	it("git tab maps url/branch to custom_git_* fields", () => {
		const body = buildSaveGitProviderBody("git", {
			gitUrl: "https://github.com/owner/repo.git",
			gitBranch: "main",
		});
		expect(body).not.toBeNull();
		expect(body!.custom_git_url).toBe("https://github.com/owner/repo.git");
		expect(body!.custom_git_branch).toBe("main");
		expect(body!.custom_git_build_path).toBe("/");
		expect(body!.repo_url).toBeUndefined();
	});

	it("provider tabs map the selected repo url + branch to custom_git_* fields", () => {
		const body = buildSaveGitProviderBody("github", {
			selectedRepoUrl: "https://github.com/owner/repo.git",
			selectedRepoFullName: "owner/repo",
			selectedBranch: "develop",
			buildPath: "/app",
			enableSubmodules: true,
		});
		expect(body).toEqual({
			custom_git_url: "https://github.com/owner/repo.git",
			custom_git_branch: "develop",
			custom_git_build_path: "/app",
			enable_submodules: true,
		});
	});

	it("provider tabs fall back to the full repo name when no clone url exists", () => {
		const body = buildSaveGitProviderBody("gitlab", {
			selectedRepoFullName: "group/project",
			selectedBranch: "main",
		});
		expect(body!.custom_git_url).toBe("group/project");
	});

	it("docker and upload tabs do not use save-git-provider", () => {
		expect(buildSaveGitProviderBody("docker", {})).toBeNull();
		expect(buildSaveGitProviderBody("upload", {})).toBeNull();
	});
});
