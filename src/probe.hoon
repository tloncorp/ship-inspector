::  What a probe takes with it to the ship.
::
::    A probe is one call into this core, sent with the arms that call needs
::    and no others. The ship parses a probe afresh on every request and is
::    slower the longer it is, so the comments and the layout stay behind:
::    see compact() in probe.rs.
::
::    The value being looked into is a noun whose type the client holds, so
::    nothing here is typed more closely than it has to be. A place inside a
::    noun is given as an axis.
::
|%
::  +tag: an answer headed by its mug, or 0 if that is the mug already known
::
::    A mug is never 0, so 0 serves when nothing is known.
::
++  tag
  |=  [known=@ answer=*]
  =/  sum  (mug answer)
  ?:  =(sum known)
    0
  [sum answer]
::  +as-list, +as-tree: a noun known to be a list, or a tree, as one
::
::    A map and a set are both trees. The cast goes through the type alone,
::    where a mold would walk the whole noun.
::
++  as-list
  |=  noun=*
  !<((list) [-:!>(*(list)) noun])
::
++  as-tree
  |=  noun=*
  !<((tree) [-:!>(*(tree)) noun])
::  +list-length, +tree-size: how many items a list has, or a tree
::
::    These are what a caller names to have something counted.
::
++  list-length
  |=  noun=*
  (lent (as-list noun))
::
++  tree-size
  |=  noun=*
  ~(wyt in (as-tree noun))
::  +prune: a noun cut down to a budget of cells
::
::    An atom of up to 64 bytes is given as it is, and a larger one as
::    [0 size first-64-bytes]. A cell is given as [1 head tail] while the
::    budget lasts, and whatever is past it as [2 0].
::
++  prune
  |=  [noun=* budget=@ud]
  ^-  [pruned=* budget=@ud]
  ?@  noun
    :_  budget
    ?:  (lte (met 3 noun) 64)
      noun
    [0 (met 3 noun) (end [3 64] noun)]
  ?:  =(0 budget)
    [[2 0] 0]
  =/  head  $(noun -.noun, budget (dec budget))
  =/  tail  $(noun +.noun, budget budget.head)
  [[1 pruned.head pruned.tail] budget.tail]
::  +root: the mug of a root's type, and its value pruned
::
++  root
  |=  [=vase budget=@ud]
  [(mug p.vase) pruned:(prune q.vase budget)]
::  +typed-root: the same with the type itself, as a cape, for a first look
::
::    The mug in front is the mug of what +root gives, so that the root can
::    be asked about again without its type.
::
++  typed-root
  |=  [=vase budget=@ud]
  =/  [type-mug=@ pruned=*]  (root vase budget)
  [(mug [type-mug pruned]) type-mug ~(dole us p.vase) pruned]
::  +fields: the parts of a noun at some axes, each pruned and maybe counted
::
::    .count is the gate to count a part with, where it is one to count:
::    +list-length or +tree-size. The count is 0 without one.
::
++  fields
  |=  [noun=* asks=(list [axis=@ budget=@ud count=(unit $-(* @))])]
  %+  turn  asks
  |=  [axis=@ budget=@ud count=(unit $-(* @))]
  =/  part  .*(noun [0 axis])
  :-  pruned:(prune part budget)
  ?~  count
    0
  (u.count part)
::  +list-page: the length of a list, and a run of its items pruned
::
++  list-page
  |=  [noun=* offset=@ud limit=@ud budget=@ud]
  =/  items  (as-list noun)
  :-  (lent items)
  %+  turn  (scag limit (slag offset items))
  |=  item=*
  pruned:(prune item budget)
::  +walk: a run of the nodes of a tree, in order
::
::    Gives at most .limit nodes, starting after the node at the axis
::    .cursor, or from the beginning if that is 0, and going backwards if
::    .descending. Each comes as [axis item], the last one reached first.
::    Only the nodes given and the way down to the cursor are touched.
::
++  walk
  |=  [node=(tree) cursor=@ limit=@ud descending=?]
  =|  rows=(list [axis=@ item=*])
  =/  axis=@  1
  |-
  ^-  [rows=(list [axis=@ item=*]) limit=@ud]
  ?:  |(=(0 limit) ?=(~ node))
    [rows limit]
  ::  the two sides of the node in the order the walk takes them, and the
  ::  axis of each
  ::
  =/  [first=(tree) second=(tree) first-axis=@ second-axis=@]
    ?:  descending
      [r.node l.node 7 6]
    [l.node r.node 6 7]
  ::  a cursor to a node under this one starts with the axis of the side
  ::  that node is on, and goes .onward from there
  ::
  =/  [side=@ onward=@]
    ?:  (lte cursor 1)
      [0 0]
    [(peg 3 (cap (mas cursor))) (mas (mas cursor))]
  ::  the cursor is this node or on the second side, so this node and the
  ::  first side came before it
  ::
  ?:  |(=(1 cursor) =(side second-axis))
    $(node second, axis (peg axis second-axis), cursor onward)
  =/  done  $(node first, axis (peg axis first-axis), cursor onward)
  ?:  =(0 limit.done)
    done
  %=  $
    node  second
    axis  (peg axis second-axis)
    cursor  0
    rows  [[axis n.node] rows.done]
    limit  (dec limit.done)
  ==
::  +row: the item of a node of a tree with its axis, pruned
::
::    .budgets is one budget for the item, or where the item is a
::    [key value] pair, one for each.
::
++  row
  |=  [axis=@ item=* budgets=$@(@ud [key=@ud value=@ud])]
  :-  axis
  ?@  budgets
    pruned:(prune item budgets)
  ?@  item
    [item 0]
  [pruned:(prune -.item key.budgets) pruned:(prune +.item value.budgets)]
::  +tree-page: a run of the nodes of a map or a set, as rows
::
::    In front goes the number of nodes in all, if there is a gate to count
::    them with, and 0 if not: see +fields.
::
++  tree-page
  |=  $:  noun=*
          cursor=@
          limit=@ud
          descending=?
          budgets=$@(@ud [key=@ud value=@ud])
          count=(unit $-(* @))
      ==
  :-  ?~(count 0 (u.count noun))
  %+  turn  rows:(walk (as-tree noun) cursor limit descending)
  |=  [axis=@ item=*]
  (row axis item budgets)
::  +literal: the atom that the text of a literal stands for
::
::    The text is parsed and never run. Text that is not a literal crashes.
::
++  literal
  |=  text=@
  =/  parsed  (slay text)
  ?>  ?=([~ %$ *] parsed)
  q.p.u.parsed
::  +find-key: the axis of the node of a tree that holds a key, or 0
::
::    .paired says the items are [key value] pairs. Goes down the way a map
::    or a set is ordered, which takes one node a level.
::
++  find-key
  |=  [node=(tree) key=* paired=?]
  =/  axis=@  1
  |-
  ^-  @
  ?~  node
    0
  =/  here  ?:(paired -.n.node n.node)
  ?:  =(key here)
    axis
  ?:  (gor key here)
    $(node l.node, axis (peg axis 6))
  $(node r.node, axis (peg axis 7))
::  +scan-key: the same, by looking at every node
::
::    For a tree kept in an order of its own, as a mop is.
::
++  scan-key
  |=  [node=(tree) key=* paired=? axis=@]
  ^-  @
  ?~  node
    0
  ?:  =(key ?:(paired -.n.node n.node))
    axis
  =/  left  $(node l.node, axis (peg axis 6))
  ?.  =(0 left)
    left
  $(node r.node, axis (peg axis 7))
::  +lookup: the row of the node of a tree that holds a key
::
::    0 if no node holds it, and 1 if the key could not be made. The key
::    comes as a trap because making it can crash: see +literal.
::
++  lookup
  |=  [noun=* key=(trap) budgets=$@(@ud [key=@ud value=@ud])]
  =/  made  (mule key)
  ?:  ?=(%| -.made)
    1
  =/  tree  (as-tree noun)
  =/  paired  ?=(^ budgets)
  =/  axis  (find-key tree p.made paired)
  =?  axis  =(0 axis)  (scan-key tree p.made paired 1)
  ?:  =(0 axis)
    0
  (row axis .*(noun [0 (peg axis 2)]) budgets)
::  +trail: a way from a row down to one of its fields
::
::    Each step goes to an axis. A step with .want goes nowhere: it holds
::    only if the atom at its axis is the one wanted. That is how a trail
::    made for one case of a union tells that a row is some other case.
::
+$  trail  (list [axis=@ want=(unit @)])
::  +aim: a field of a row, by the trails that may lead to it
::
::    A row is a key and a value, and .on-key says which the trails start
::    from. The first trail that holds is the one followed.
::
+$  aim  [on-key=? trails=(list trail)]
::  +test: something asked of a field, and whether it is wanted true
::
+$  test  [=aim how=@tas arg=* want=?]
::  +hit: a row that was found: its place, its key and the fields shown
::
+$  hit  [place=@ud key=* shown=(list (unit *))]
::  +dig: the part of a noun at an axis, if the noun goes that deep
::
++  dig
  |=  [noun=* axis=@]
  ^-  (unit *)
  ?:  (lte axis 1)
    `noun
  ?@  noun
    ~
  ?:  =(2 (cap axis))
    $(noun -.noun, axis (mas axis))
  $(noun +.noun, axis (mas axis))
::  +follow: where a trail leads in a noun, if it holds there
::
++  follow
  |=  [noun=* =trail]
  ^-  (unit *)
  ?~  trail
    `noun
  =/  part  (dig noun axis.i.trail)
  ?~  part
    ~
  ?~  want.i.trail
    $(noun u.part, trail t.trail)
  ?.  =(u.part u.want.i.trail)
    ~
  $(trail t.trail)
::  +reach: the field of a row that an aim is at, if the row has it
::
++  reach
  |=  [key=* value=* =aim]
  =/  noun  ?:(on-key.aim key value)
  =/  trails  trails.aim
  |-
  ^-  (unit *)
  ?~  trails
    ~
  =/  part  (follow noun i.trails)
  ?^  part
    part
  $(trails t.trails)
::  +judge: whether a field is as a test asks
::
::    %head is for a value that may carry a tag: it compares the head of a
::    cell, or an atom whole. %has looks for text in the first 512 bytes.
::
++  judge
  |=  [part=* how=@tas arg=*]
  ^-  ?
  ?+  how  |
    %is  =(part arg)
    %head  =(arg ?^(part -.part part))
    %min  &(?=(@ part) ?=(@ arg) (gte part arg))
    %max  &(?=(@ part) ?=(@ arg) (lte part arg))
    %has  &(?=(@ part) ?=(@ arg) ?=(^ (find (trip arg) (trip (end [3 512] part)))))
  ==
::  +passes: whether a row meets every test
::
::    A row without a field fails whatever is asked of that field.
::
++  passes
  |=  [key=* value=* tests=(list test)]
  ^-  ?
  ?~  tests
    &
  =/  part  (reach key value aim.i.tests)
  ?~  part
    |
  ?.  =(want.i.tests (judge u.part how.i.tests arg.i.tests))
    |
  $(tests t.tests)
::  +unpack: the key and the value of a row
::
::    .paired says an item is a [key value] pair; any other item is its own
::    key. .open, when there is one, makes the value from the key instead,
::    for rows that only name what they stand for.
::
++  unpack
  |=  [item=* paired=? open=(unit $-(* *))]
  ^-  [key=* value=*]
  =/  [key=* value=*]
    ?:  &(paired ?=(^ item))
      item
    [item item]
  ?~  open
    [key value]
  [key (u.open key)]
::  +search: the rows among some that meet every test
::
::    Stops once it has .limit of them. Answers with how many rows it got
::    through and the rows it found, last first: each with its place among
::    those gone through, its key, and the fields of .shows cut to .budget.
::
++  search
  |=  $:  items=(list)
          paired=?
          open=(unit $-(* *))
          tests=(list test)
          shows=(list aim)
          limit=@ud
          budget=@ud
      ==
  =|  [seen=@ud found=(list hit)]
  |-
  ^-  [seen=@ud found=(list hit)]
  ?:  |(?=(~ items) =(0 limit))
    [seen found]
  =/  [key=* value=*]  (unpack i.items paired open)
  ?.  (passes key value tests)
    $(items t.items, seen +(seen))
  =/  shown
    %+  turn  shows
    |=  =aim
    =/  part  (reach key value aim)
    ?~  part
      ~
    `pruned:(prune u.part budget)
  %=  $
    items  t.items
    seen  +(seen)
    limit  (dec limit)
    found  [[seen pruned:(prune key budget) shown] found]
  ==
::  +gist: what a field counts as in a tally
::
::    A short atom counts as itself, and a cell with a tag as its tag.
::    Anything else counts by what kind of thing it is: 2 a cell without a
::    tag, 3 a field the row does not have, 4 a long atom, 5 a long tag.
::
++  gist
  |=  part=(unit *)
  ^-  [kind=@ what=@]
  ?~  part
    [3 0]
  =/  [kind=@ what=*]
    ?^  u.part
      [1 -.u.part]
    [0 u.part]
  ?^  what
    [2 0]
  ?:  (gth (met 3 what) 64)
    [(add 4 kind) 0]
  [kind what]
::  +census: what each of some rows counts as at one field, last row first
::
++  census
  |=  [items=(list) paired=? open=(unit $-(* *)) =aim]
  =|  gists=(list [kind=@ what=@])
  |-
  ^-  (list [kind=@ what=@])
  ?~  items
    gists
  =/  [key=* value=*]  (unpack i.items paired open)
  $(items t.items, gists [(gist (reach key value aim)) gists])
--
