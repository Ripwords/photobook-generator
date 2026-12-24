import { call } from "~/ipc/commands";
import { ref } from "vue";
import { useBusy } from "~/composables/useBusy";
import type { ProjectListItem } from "~/types/book";

/** The shell owns one library list shared by the sidebar and library. */
export function useProjects() {
  const projects = ref<ProjectListItem[]>([]);
  const { busy, error, guard } = useBusy();
  let latest = 0;

  async function refresh() {
    const request = ++latest;
    try {
      const list = await call("list_projects");
      if (request === latest) projects.value = list;
    } catch (e) {
      if (request === latest) throw e;
    }
  }

  async function reload() {
    await guard(refresh);
  }

  /**
   * Moves a saved project to the trash and refreshes the list. True if it
   * went, which is when the caller offers Undo (`restoreProject`); the
   * trash is emptied of books deleted over 30 days ago. Exported files on
   * disk and the shared analysis cache are untouched; see the
   * `delete_project` command on the Rust side.
   */
  async function deleteProject(id: number): Promise<boolean> {
    const deleted = await guard(async () => {
      await call("delete_project", { id });
      return true;
    });
    if (!deleted) return false;
    // Trash succeeded even if listing fails. Close the editor and offer Undo.
    projects.value = projects.value.filter((project) => project.id !== id);
    await reload();
    return true;
  }

  /** Takes a deleted project back out of the trash and refreshes the list. */
  async function restoreProject(id: number) {
    await guard(async () => {
      await call("restore_project", { id });
      await refresh();
    });
  }

  /** Renames a saved project and refreshes the list. */
  async function renameProject(id: number, name: string) {
    await guard(async () => {
      await call("rename_project", { id, name });
      await refresh();
    });
  }

  /** Stars or unstars a saved project and refreshes the list. True if it took. */
  async function setFavourite(id: number, favourite: boolean): Promise<boolean> {
    return (await guard(async () => {
      await call("set_favourite", { id, favourite });
      await refresh();
      return true;
    })) ?? false;
  }

  /** Selects `path` in Finder. Changes nothing, so a failure only sets `error`. */
  async function reveal(path: string) {
    await guard(() => call("reveal_in_finder", { path }));
  }

  return {
    projects,
    busy,
    error,
    reload,
    deleteProject,
    restoreProject,
    renameProject,
    setFavourite,
    reveal,
  };
}
