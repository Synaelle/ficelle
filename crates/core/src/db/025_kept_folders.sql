-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Tags are shown as folders, a note in one at a time: a folder stays when its
-- last note leaves it, until it is deleted. Those there already are kept too,
-- the step's code tells the other devices.

UPDATE tags SET explicit = 1;
