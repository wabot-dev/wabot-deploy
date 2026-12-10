-- What a node was told to run for a service another node placed here, as
-- the JSON that arrived, without the credential it travelled with.
--
-- The rows beside it are what this node's pages and reports read; this is
-- what a copy is started from (`docs/network.md`, phase 14). Kept whole
-- because a node reads past the fields it is too old to know: node-l1 took
-- an instruction carrying `ports` while on 0.47.2 and bound none until the
-- next deployment, having nowhere to find them once it was updated. NULL
-- for a service of this node's own, whose instruction is built from its
-- rows, and for a copy held since before this column, whose first is made
-- from its rows.
--
-- **Outside `COLUMNS` and `decode`** in `repositories::services`: it is
-- not part of a service anybody edits, and every reader of a service
-- would carry it.
ALTER TABLE service ADD COLUMN "held" TEXT;

-- When this service was last asked to start afresh, in milliseconds.
--
-- A deployment leaves alone a copy that already runs what its instruction
-- says, so a restart with nothing changed has to be something the
-- instruction says: copies started before this are replaced, on every node
-- holding one. Deploy used to restart the copies on its own node and say
-- nothing to the others.
ALTER TABLE service ADD COLUMN "afresh_at" INTEGER;
