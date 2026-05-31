/**
 * Barrel exports for shared components.
 * Maps to: dokploy/apps/dokploy/components/shared/
 */

// Editor components — maps to dokploy/apps/dokploy/components/shared/code-editor.tsx
// and dokploy/apps/dokploy/components/shared/alert-block.tsx
export { default as AlertBlock } from "./AlertBlock.svelte";
export type { AlertBlockProps } from "./AlertBlock.svelte";

export { default as CodeEditor } from "./CodeEditor.svelte";
export type { CodeEditorProps } from "./CodeEditor.svelte";

export { default as EnvEditor } from "./EnvEditor.svelte";
export type { EnvEditorProps, EnvVariable } from "./EnvEditor.svelte";

export { default as YamlEditor } from "./YamlEditor.svelte";
export type { YamlEditorProps } from "./YamlEditor.svelte";

// Chart components
export { default as CpuChart } from "./CpuChart.svelte";
export type { CpuChartProps } from "./CpuChart.svelte";

export { default as MemoryChart } from "./MemoryChart.svelte";
export type { MemoryChartProps } from "./MemoryChart.svelte";

export { default as NetworkChart } from "./NetworkChart.svelte";
export type { NetworkChartProps } from "./NetworkChart.svelte";

export { default as DiskChart } from "./DiskChart.svelte";
export type { DiskChartProps } from "./DiskChart.svelte";

// Utilities and types
export {
	convertMemoryToBytes,
	formatSize,
	formatTimestamp,
	formatMemoryValue,
	CHART_COLORS,
} from "./chart-utils.js";

export type {
	CpuDataPoint,
	MemoryDataPoint,
	NetworkDataPoint,
	BlockDataPoint,
	DiskDataPoint,
	CpuMetric,
	MemoryMetric,
	NetworkMetric,
	DiskMetric,
	BlockIOMetric,
	DockerStats,
	DockerStatsJSON,
} from "./chart-utils.js";

// Breadcrumb navigation — maps to dokploy/apps/dokploy/components/shared/breadcrumb-sidebar.tsx
export { default as Breadcrumb } from "./Breadcrumb.svelte";
export type { BreadcrumbProps, BreadcrumbEntry, BreadcrumbDropdownItem } from "./Breadcrumb.svelte";

export { default as BreadcrumbItem } from "./BreadcrumbItem.svelte";
export type { BreadcrumbItemProps, BreadcrumbItemDropdownEntry } from "./BreadcrumbItem.svelte";

// File upload components — maps to dokploy/apps/dokploy/components/ui/dropzone.tsx
// and dokploy/apps/dokploy/components/dashboard/docker/upload/upload-file-modal.tsx
export { default as DropZone } from "./DropZone.svelte";
export type { DropZoneProps } from "./DropZone.svelte";

export { default as FileUploader } from "./FileUploader.svelte";
export type { FileUploaderProps, UploadStatus } from "./FileUploader.svelte";

// Command palette — maps to dokploy/apps/dokploy/components/dashboard/search-command.tsx
export { default as CommandPalette } from "./CommandPalette.svelte";
export type { CommandPaletteProps, CommandPaletteEntry } from "./CommandPalette.svelte";

export { default as CommandItem } from "./CommandItem.svelte";
export type { CommandItemEntryProps } from "./CommandItem.svelte";

// Search, filter, and sort components
// Maps to: dokploy/apps/dokploy/components/shared/tag-filter.tsx,
//          dokploy/apps/dokploy/components/shared/focus-shortcut-input.tsx,
//          dokploy/apps/dokploy/components/dashboard/projects/show.tsx (sort select)
export { default as SearchInput } from "./SearchInput.svelte";
export type { SearchInputProps } from "./SearchInput.svelte";

export { default as SortDropdown } from "./SortDropdown.svelte";
export type { SortDropdownProps, SortOption } from "./SortDropdown.svelte";

export { default as FilterBar } from "./FilterBar.svelte";
export type { FilterBarProps, FilterTag } from "./FilterBar.svelte";

// Copy to clipboard components — maps to Dokploy's copy-to-clipboard usage patterns:
//   dokploy/apps/dokploy/components/shared/toggle-visibility-input.tsx (Clipboard button),
//   dokploy/apps/dokploy/components/dashboard/docker/logs/docker-logs-id.tsx (Copy/Check icon toggle),
//   dokploy/apps/dokploy/components/dashboard/settings/servers/setup-server.tsx (copyToClipboard utility),
//   dokploy/apps/dokploy/components/dashboard/settings/api/add-api-key.tsx (copy button with toast)
export { default as CopyButton } from "./CopyButton.svelte";
export type { CopyButtonProps } from "./CopyButton.svelte";

export { default as CopyToClipboard } from "./CopyToClipboard.svelte";
export type { CopyToClipboardProps } from "./CopyToClipboard.svelte";

// Data table enhancement components
// Maps to: dokploy/apps/dokploy/components/proprietary/audit-logs/data-table.tsx (pagination),
//          dokploy/apps/dokploy/components/proprietary/audit-logs/columns.tsx (sortable headers),
//          dokploy/apps/dokploy/components/dashboard/swarm/applications/columns.tsx (row actions),
//          dokploy/apps/dokploy/components/dashboard/swarm/applications/data-table.tsx (empty/loading)
export { default as DataTablePagination } from "./DataTablePagination.svelte";
export type { DataTablePaginationProps } from "./DataTablePagination.svelte";

export { default as ColumnHeader } from "./ColumnHeader.svelte";
export type { ColumnHeaderProps, SortDirection } from "./ColumnHeader.svelte";

export { default as RowActions } from "./RowActions.svelte";
export type { RowActionsProps, RowActionItem } from "./RowActions.svelte";

export { default as EmptyRow } from "./EmptyRow.svelte";
export type { EmptyRowProps } from "./EmptyRow.svelte";

export { default as LoadingSkeleton } from "./LoadingSkeleton.svelte";
export type { LoadingSkeletonProps, SkeletonVariant } from "./LoadingSkeleton.svelte";

// Loading indicator components
// Maps to: dokploy/apps/dokploy/components/ui/button.tsx (Loader2 animate-spin),
//          dokploy/apps/dokploy/components/shared/drawer-logs.tsx (Loader2 loading),
//          dokploy/apps/dokploy/components/ui/progress.tsx (Progress bar),
//          dokploy/apps/dokploy/components/dashboard/settings/billing/show-billing.tsx (determinate progress),
//          dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx (monitoring progress)
export { default as Spinner } from "./Spinner.svelte";
export type { SpinnerProps, SpinnerSize } from "./Spinner.svelte";

export { default as ProgressBar } from "./ProgressBar.svelte";
export type { ProgressBarProps, ProgressBarVariant } from "./ProgressBar.svelte";

// Form field components — maps to dokploy/apps/dokploy/components/ui/form.tsx
// (FormItem, FormLabel, FormMessage) and Dokploy's form field usage patterns
// throughout the dashboard (handle-registry, add-permissions, update-database-password)
export { default as FormField } from "./FormField.svelte";
export type { FormFieldProps } from "./FormField.svelte";

export { default as SelectField } from "./SelectField.svelte";
export type { SelectFieldProps, SelectOption } from "./SelectField.svelte";

export { default as CheckboxField } from "./CheckboxField.svelte";
export type { CheckboxFieldProps } from "./CheckboxField.svelte";

export { default as ArrayField } from "./ArrayField.svelte";
export type { ArrayFieldProps, ArrayFieldItem } from "./ArrayField.svelte";

// Error handling components — maps to dokploy/apps/dokploy/pages/_error.tsx (error boundary),
// dokploy/apps/dokploy/components/shared/alert-block.tsx (error variant),
// dokploy/apps/dokploy/pages/register.tsx (inline error with AlertTriangle),
// dokploy/apps/dokploy/components/shared/update-database-password.tsx (error state pattern)
export { default as ErrorBoundary } from "./ErrorBoundary.svelte";
export type { ErrorBoundaryProps } from "./ErrorBoundary.svelte";

export { default as ErrorAlert } from "./ErrorAlert.svelte";
export type { ErrorAlertProps } from "./ErrorAlert.svelte";

export { default as RetryButton } from "./RetryButton.svelte";
export type { RetryButtonProps, RetryButtonIcon } from "./RetryButton.svelte";

// Empty state components — maps to Dokploy's empty/no-data/loading placeholder patterns
// References: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (no-projects),
//             dokploy/apps/dokploy/components/dashboard/swarm/containers/empty-states.tsx,
//             dokploy/apps/dokploy/components/dashboard/swarm/applications/show-applications.tsx ("No data found"),
//             dokploy/apps/dokploy/components/dashboard/docker/mounts/show-container-mounts.tsx ("No mounts found"),
//             dokploy/apps/dokploy/components/dashboard/settings/api/show-api-keys.tsx ("No API keys found"),
//             dokploy/apps/dokploy/components/shared/tag-selector.tsx (CommandEmpty)
export { default as EmptyState } from "./EmptyState.svelte";
export type { EmptyStateProps } from "./EmptyState.svelte";

export { default as NoData } from "./NoData.svelte";
export type { NoDataProps } from "./NoData.svelte";

export { default as Placeholder } from "./Placeholder.svelte";
export type { PlaceholderProps, PlaceholderVariant } from "./Placeholder.svelte";

// Enhanced tab components — maps to Dokploy's tab patterns throughout service detail pages
// References:
//   dokploy/apps/dokploy/pages/dashboard/project/[projectId]/environment/[environmentId]/services/application/[applicationId].tsx
//   dokploy/apps/dokploy/pages/dashboard/project/[projectId]/environment/[environmentId]/services/compose/[composeId].tsx
//   dokploy/apps/dokploy/components/dashboard/application/general/generic/show.tsx (underline variant with icons)
//   dokploy/apps/dokploy/pages/dashboard/deployments.tsx (simple tab switching)
//   dokploy/apps/dokploy/pages/dashboard/swarm.tsx (overview/containers tabs)
export { default as EnhancedTabs } from "./EnhancedTabs.svelte";
export type { EnhancedTabsProps, TabItem, TabVariant } from "./EnhancedTabs.svelte";

export { default as TabContent } from "./TabContent.svelte";
export type { TabContentProps, TabContentVariant } from "./TabContent.svelte";

// Dialog variant components — maps to dokploy/apps/dokploy/components/shared/dialog-action.tsx
// and Dokploy's AlertDialog usage patterns throughout the dashboard.
// References:
//   dokploy/apps/dokploy/components/shared/dialog-action.tsx (base dialog action pattern),
//   dokploy/apps/dokploy/components/dashboard/projects/show.tsx (delete project with confirmation),
//   dokploy/apps/dokploy/components/dashboard/shared/rebuild-database.tsx (danger zone with destructive action),
//   dokploy/apps/dokploy/components/dashboard/settings/web-server/update-webserver.tsx (warning with proceed)
export { default as ConfirmDialog } from "./ConfirmDialog.svelte";
export type { ConfirmDialogProps } from "./ConfirmDialog.svelte";

export { default as DeleteDialog } from "./DeleteDialog.svelte";
export type { DeleteDialogProps } from "./DeleteDialog.svelte";

export { default as WarningDialog } from "./WarningDialog.svelte";
export type { WarningDialogProps } from "./WarningDialog.svelte";
