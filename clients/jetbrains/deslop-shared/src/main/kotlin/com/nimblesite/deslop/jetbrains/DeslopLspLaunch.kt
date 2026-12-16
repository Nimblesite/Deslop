package com.nimblesite.deslop.jetbrains

import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.openapi.project.Project
import java.nio.file.Path

/**
 * [JETBRAINS-SETTINGS] The deslop-lsp launch arguments shared by every JetBrains
 * surface: the workspace root only. The LSP reads every setting from `.deslop.toml`.
 */
internal fun buildLspParameters(workspaceRoot: Path): List<String> = listOf(workspaceRoot.toString())

/** The project's workspace root, falling back to the process working directory. */
internal fun deslopWorkspaceRoot(project: Project): Path =
    Path.of(project.basePath ?: System.getProperty("user.dir"))

/**
 * Builds the identical deslop-lsp command line consumed by both the native
 * (ProjectWideLspServerDescriptor) and LSP4IJ (StreamConnectionProvider) surfaces,
 * so the launched process never drifts between IDE families.
 */
fun buildLspCommandLine(
    binary: DeslopResolvedBinary,
    project: Project,
): GeneralCommandLine {
    val workspaceRoot = deslopWorkspaceRoot(project)
    return GeneralCommandLine(binary.path.toString())
        .withParameters(buildLspParameters(workspaceRoot))
        .withWorkDirectory(workspaceRoot.toFile())
}
