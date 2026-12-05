SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '10min';

-- Messages saved before author edits have their original, unedited revision.
UPDATE chat_messages SET body = jsonb_set(body, '{revision}', '0')
WHERE NOT (body ? 'revision');

ALTER TABLE chat_messages ADD CONSTRAINT chat_message_revision_present
    CHECK (body ? 'revision' AND jsonb_typeof(body->'revision') = 'number') NOT VALID;
