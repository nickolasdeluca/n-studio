/* PostgreSQL fixture: what the explorer, the viewers, completion and the
   grid are tested against. Runs on PostgreSQL 15 and later, once, on an
   empty database. Nothing here is from a real database. */

create extension if not exists citext;

create schema sales;
create schema "Mixed Case";
comment on schema sales is 'Orders and what they hold';

create type sales.status as enum ('open', 'paid', 'cancelled');
create type sales.address as (street text, city text, zip varchar(9));
create type sales.price_range as range (subtype = numeric);
create domain sales.money_value as numeric(18, 4) default 0 not null check (value >= 0);
comment on domain sales.money_value is 'Never negative';

create sequence sales.order_number start with 1000 increment by 10;

create table public.tipos (
  id            integer primary key,
  c_smallint    smallint,
  c_bigint      bigint,
  c_numeric     numeric(18, 4),
  c_real        real,
  c_double      double precision,
  c_bool        boolean,
  c_date        date,
  c_time        time,
  c_timestamp   timestamp,
  c_timestamptz timestamptz,
  c_interval    interval,
  c_char        char(10),
  c_varchar     varchar(100),
  c_text        text,
  c_citext      citext,
  c_bytea       bytea,
  c_uuid        uuid,
  c_json        json,
  c_jsonb       jsonb,
  c_inet        inet,
  c_int_array   integer[],
  c_status      sales.status,
  c_nullable    varchar(50)
);
comment on table public.tipos is 'Every type the grid shows';
comment on column public.tipos.c_jsonb is 'A document';

insert into public.tipos values
  (1, 1, 9007199254740993, 1234.5678, 1.5, 2.25, true, '2024-02-29', '13:45:00', '2024-02-29 13:45:00.123',
   '2024-02-29 13:45:00+00', '1 day 2 hours', 'abc', 'Ação €', 'text', 'MiXeD', '\x00ff', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11',
   '{"a": 1}', '{"b": [1, 2]}', '192.168.0.1/24', '{1,2,3}', 'paid', null),
  (2, null, null, null, null, null, false, null, null, null, null, null, null, null, null, null, null, null,
   null, null, null, '{}', 'open', 'x');

create table sales.customer (
  id        integer generated always as identity primary key,
  name      varchar(100) not null,
  email     citext unique,
  address   sales.address,
  created   timestamptz not null default now()
);

create table sales."order" (
  id          bigint primary key default nextval('sales.order_number'),
  customer_id integer not null references sales.customer (id) on delete cascade,
  status      sales.status not null default 'open',
  total       sales.money_value,
  discount    numeric(5, 2) check (discount between 0 and 100),
  total_net   numeric generated always as (total * (1 - coalesce(discount, 0) / 100)) stored,
  constraint order_total_positive check (total >= 0)
);
comment on column sales."order".total is 'Before the discount';
create index order_customer on sales."order" (customer_id);
create index order_open on sales."order" (customer_id) where status = 'open';
create index customer_name_lower on sales.customer (lower(name));

create table sales.order_item (
  order_id bigint references sales."order" (id),
  line     smallint,
  product  text not null,
  quantity integer not null default 1,
  primary key (order_id, line)
);

create function sales.touch_order() returns trigger language plpgsql as $$
begin
  -- A ; inside a body
  new.total := coalesce(new.total, 0);
  return new;
end;
$$;
create trigger order_touch before insert or update of total on sales."order"
  for each row execute function sales.touch_order();

create view sales.open_orders as
  select o.id, c.name, o.total from sales."order" o join sales.customer c on c.id = o.customer_id where o.status = 'open';
comment on view sales.open_orders is 'What is still to be paid';

create materialized view sales.totals_by_customer as
  select customer_id, sum(total) as total from sales."order" group by customer_id;
create unique index totals_by_customer_id on sales.totals_by_customer (customer_id);

create function sales.order_total(p_order bigint) returns numeric language sql stable
begin atomic
  select coalesce(sum(quantity), 0) from sales.order_item where order_id = p_order;
end;
create function sales.order_total(p_order bigint, p_with_tax boolean) returns numeric language sql stable
  as 'select sales.order_total(p_order) * case when p_with_tax then 1.1 else 1 end';
comment on function sales.order_total(bigint) is 'Items in an order';

create procedure sales.cancel_order(p_order bigint, inout p_done boolean default false) language plpgsql as $$
begin
  update sales."order" set status = 'cancelled' where id = p_order;
  p_done := found;
end;
$$;

create table "Mixed Case"."Odd Table" ("Id" integer primary key, "select" text);
