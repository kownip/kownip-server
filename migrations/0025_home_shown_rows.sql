-- The preference `home` says which rows show in one map, `shownRows`, and where
-- they are in `customOrder` alone. `continueWatching` and `rowOrder` go.
--
-- `continueWatching: false` becomes `shownRows: {"row:continue": false}`. A row
-- that the map does not name has its default, which is on, so `true` becomes
-- nothing. `customOrder` was in use only while `rowOrder` was `custom`. With any
-- other value, or none, it goes, or an order that the person had left would
-- come back. `heroBanner` and `version` stay.
--
-- `updated_at` stays: it says when the person changed the document, and no
-- client compares it.

-- @sqlite
UPDATE user_preferences SET value = json_remove(
    CASE WHEN json_type(value, '$.continueWatching') = 'false'
        THEN json_set(value, '$.shownRows', json('{"row:continue":false}'))
        ELSE value
    END,
    '$.continueWatching',
    '$.rowOrder',
    CASE WHEN json_extract(value, '$.rowOrder') = 'custom' THEN '$.rowOrder' ELSE '$.customOrder' END
)
WHERE key = 'home';
-- @end

-- @postgres
UPDATE user_preferences SET value = (
    (value::jsonb - 'continueWatching' - 'rowOrder'
        - CASE WHEN value::jsonb ->> 'rowOrder' = 'custom' THEN 'rowOrder' ELSE 'customOrder' END)
    || CASE WHEN value::jsonb -> 'continueWatching' = 'false'::jsonb
        THEN '{"shownRows": {"row:continue": false}}'::jsonb
        ELSE '{}'::jsonb
    END
)::text
WHERE key = 'home';
-- @end
