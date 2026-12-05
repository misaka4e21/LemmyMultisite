# Frontend changes

The frontend is maintained in `misaka4e21/lemmyms-ui`, outside this repository. `frontend.patch` targets commit `e004d7d555f25db43886a805bd1e866a5864f3f5` of that repository. Apply it in a frontend checkout with `git apply /path/to/frontend.patch`.

The patch adds community policy controls, invitation privacy settings, invitation actions, a pending-invitation page and badge, remote-invitation issuer fallback, and English, Simplified Chinese and Traditional Chinese text. It uses the existing JavaScript client wrapper for the new API routes. It requires the backend changes in this OpenSpec change.

The policy mapping unit test, TypeScript check, and lint of the changed frontend files were run against the temporary frontend checkout. Browser and federation integration tests remain necessary.
