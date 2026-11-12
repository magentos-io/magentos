/** What the Code screen keeps in its URL, so a link opens the same file of the
 * same commit. */
export type CodeSearch = {
  /** Repository to browse; the project's first one when absent. */
  repo?: string;
  /** Branch name, or a commit, to read; the default branch when absent. */
  ref?: string;
  /** The commit `ref` resolved to when browsing began. Once set, every page
   * reads it, so the tree stays one tree while the branch moves. */
  at?: string;
  /** Directory listed; the root when absent. */
  dir?: string;
  /** File open in the viewer. */
  file?: string;
};
