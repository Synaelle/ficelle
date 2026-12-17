-- SPDX-License-Identifier: AGPL-3.0-or-later
-- The server takes no feedback reports any more: their settings go. The
-- reports had a file of their own, deleted at the start (db.rs).

DELETE FROM settings WHERE key = 'feedback' OR key LIKE 'feedback\_%' ESCAPE '\';
