-- What the node that owns a name said about it, as it arrived, on the claim
-- this node holds for it.
--
-- A route is what this node's version made of the instruction. One that
-- learns a field later has nothing to read it from: the owner says a thing
-- again only when it changes, so a redirect sent to a node too old to read
-- it stayed a proxy after that node was updated. `service.held` is the
-- same column for a copy.

ALTER TABLE claim ADD COLUMN "said" TEXT;
