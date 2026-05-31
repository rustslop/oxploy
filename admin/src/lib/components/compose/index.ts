/**
 * Barrel exports for compose components.
 * Maps to: dokploy/apps/dokploy/components/dashboard/compose/
 */

// Compose YAML file editor — maps to dokploy/apps/dokploy/components/dashboard/compose/general/compose-file-editor.tsx
export { default as ComposeEditor } from "./ComposeEditor.svelte";
export type { ComposeEditorProps } from "./ComposeEditor.svelte";

// Deploy/Reload/Start/Stop actions + Autodeploy toggle — maps to
// dokploy/apps/dokploy/components/dashboard/compose/general/actions.tsx
export { default as ComposeActions } from "./ComposeActions.svelte";
export type { ComposeActionsProps } from "./ComposeActions.svelte";

// General settings card with deploy settings — maps to
// dokploy/apps/dokploy/components/dashboard/compose/general/show.tsx
export { default as ComposeGeneral } from "./ComposeGeneral.svelte";
export type { ComposeGeneralProps } from "./ComposeGeneral.svelte";

// Converted compose preview dialog — maps to
// dokploy/apps/dokploy/components/dashboard/compose/general/show-converted-compose.tsx
export { default as ShowConvertedCompose } from "./ShowConvertedCompose.svelte";
export type { ShowConvertedComposeProps } from "./ShowConvertedCompose.svelte";

// Compose randomization panel — maps to
// dokploy/apps/dokploy/components/dashboard/compose/general/randomize-compose.tsx
export { default as RandomizeCompose } from "./RandomizeCompose.svelte";
export type { RandomizeComposeProps } from "./RandomizeCompose.svelte";

// Update compose name/description dialog — maps to
// dokploy/apps/dokploy/components/dashboard/compose/update-compose.tsx
export { default as UpdateComposeDialog } from "./UpdateComposeDialog.svelte";
export type { UpdateComposeDialogProps } from "./UpdateComposeDialog.svelte";

// Delete compose confirmation dialog — maps to
// dokploy/apps/dokploy/components/dashboard/compose/delete-service.tsx (compose variant)
export { default as DeleteComposeDialog } from "./DeleteComposeDialog.svelte";
export type { DeleteComposeDialogProps } from "./DeleteComposeDialog.svelte";

// Container table with lifecycle actions — maps to
// dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx
export { default as ComposeContainers } from "./ComposeContainers.svelte";
export type { ComposeContainersProps } from "./ComposeContainers.svelte";

// Log viewer with container selection — maps to
// dokploy/apps/dokploy/components/dashboard/compose/logs/show.tsx
export { default as ComposeLogs } from "./ComposeLogs.svelte";
export type { ComposeLogsProps } from "./ComposeLogs.svelte";

// Run command override — maps to
// dokploy/apps/dokploy/components/dashboard/compose/advanced/add-command.tsx
export { default as AddCommandCompose } from "./AddCommandCompose.svelte";
export type { AddCommandComposeProps } from "./AddCommandCompose.svelte";

// Isolated deployment configuration — maps to
// dokploy/apps/dokploy/components/dashboard/compose/advanced/add-isolation.tsx
export { default as IsolatedDeployment } from "./IsolatedDeployment.svelte";
export type { IsolatedDeploymentProps } from "./IsolatedDeployment.svelte";
