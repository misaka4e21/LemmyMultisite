CREATE TABLE person_ban (
    person_id integer REFERENCES person (id) ON UPDATE CASCADE ON DELETE CASCADE NOT NULL,
    published_at timestamptz DEFAULT now() NOT NULL,
    PRIMARY KEY (person_id)
);

