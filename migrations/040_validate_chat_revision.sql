SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '10min';

ALTER TABLE chat_messages VALIDATE CONSTRAINT chat_message_revision_present;
