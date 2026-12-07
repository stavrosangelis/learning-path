-- Presets are no longer picked by hand, so no suggestion has the 'preset'
-- source any more. The CHECK still allows it: changing it means rebuilding the
-- table, for no gain. Suggested skills go by cascade.
DELETE FROM suggestions WHERE source = 'preset';
