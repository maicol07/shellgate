//! The connections arranged by where they are.

use crate::{Item, Kind};

/// What a group of containers is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Of a Swarm.
    Stack,
    /// Of a Swarm.
    Service,
    Compose,
}

/// A level above a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    /// That of its [`Item`], if it has one.
    pub id: String,
    pub name: String,
    /// `None` for a category of the vault.
    pub kind: Option<Kind>,
    pub role: Option<Role>,
}

#[derive(Debug)]
pub struct Branch<'a> {
    pub spot: Spot,
    /// `None` if it only holds others, such as a cluster.
    pub item: Option<&'a Item>,
    /// How many of the wanted connections are below it.
    pub count: usize,
    pub children: Vec<Branch<'a>>,
}

impl Branch<'_> {
    /// How many containers are below it.
    pub fn containers(&self) -> usize {
        let is_container = |b: &Branch| usize::from(b.spot.kind == Some(Kind::Container));
        self.children.iter().map(|b| is_container(b) + b.containers()).sum()
    }
}

/// The categories with the wanted connections, and what is above each of them.
pub fn tree<'a>(items: &'a [Item], is_wanted: impl Fn(&Item) -> bool) -> Vec<Branch<'a>> {
    let mut roots = Vec::new();
    for item in items.iter().filter(|i| is_wanted(i)) {
        let mut level = &mut roots;
        for spot in &item.place {
            let branch = enter(level, spot, items);
            branch.count += 1;
            level = &mut branch.children;
        }
        let spot = Spot { id: item.id.clone(), name: item.name.clone(), kind: Some(item.kind), role: item.role };
        enter(level, &spot, items);
    }
    sort(&mut roots);
    roots
}

/// Adds the categories without connections, each given with those above it.
pub fn add_empty(roots: &mut Vec<Branch<'_>>, categories: &[Vec<Spot>]) {
    for category in categories {
        let mut level = &mut *roots;
        for spot in category {
            level = &mut enter(level, spot, &[]).children;
        }
    }
    sort(roots);
}

fn enter<'a, 'b>(level: &'b mut Vec<Branch<'a>>, spot: &Spot, items: &'a [Item]) -> &'b mut Branch<'a> {
    let at = level.iter().position(|b| b.spot.id == spot.id).unwrap_or_else(|| {
        let item = items.iter().find(|i| i.id == spot.id);
        level.push(Branch { spot: spot.clone(), item, count: 0, children: Vec::new() });
        level.len() - 1
    });
    &mut level[at]
}

fn sort(level: &mut [Branch]) {
    // The stacks of a system before its other containers.
    level.sort_by_cached_key(|b| {
        (b.spot.kind == Some(Kind::Container), b.spot.kind, b.spot.name.to_lowercase(), b.spot.id.clone())
    });
    level.iter_mut().for_each(|b| sort(&mut b.children));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(id: &str, kind: Option<Kind>) -> Spot {
        Spot { id: id.into(), name: id.into(), kind, role: None }
    }

    fn item(id: &str, kind: Kind, place: Vec<Spot>) -> Item {
        Item {
            id: id.into(),
            name: id.into(),
            kind,
            group: String::new(),
            detail: String::new(),
            path: Vec::new(),
            place,
            role: None,
            public_ip: None,
            site: None,
            tags: Vec::new(),
            notes: None,
            last_used: None,
            production: false,
            editable: true,
            state: None,
            source: None,
            actions: Vec::new(),
            logs: false,
            files: false,
            blocked: None,
        }
    }

    #[test]
    fn connections_are_under_what_they_are_in() {
        let work = || spot("Work", None);
        let inside = || vec![work(), spot("server", Some(Kind::Server))];
        let items = [
            item("web", Kind::Container, inside()),
            item("db", Kind::Container, inside()),
            item("server", Kind::Server, vec![work()]),
            item("alone", Kind::Server, vec![spot("Home", None)]),
        ];
        let ids = |level: &[Branch]| level.iter().map(|b| b.spot.id.clone()).collect::<Vec<_>>();
        let mut all = tree(&items, |_| true);
        assert_eq!(ids(&all), ["Home", "Work"]);
        // The server is one branch, both as a place and as a connection.
        let server = &all[1].children[0];
        assert_eq!((all[1].children.len(), all[1].count, server.count), (1, 3, 2));
        assert_eq!((ids(&server.children), server.containers()), (vec!["db".into(), "web".into()], 2));
        assert_eq!(server.item.map(|i| i.id.as_str()), Some("server"));

        add_empty(&mut all, &[vec![work()], vec![work(), spot("Empty", None)]]);
        assert_eq!((all.len(), all[1].children.len(), all[1].count), (2, 2, 3));

        // What holds a wanted one is there, even if it is not wanted.
        let some = tree(&items, |i| i.id == "db");
        assert_eq!((ids(&some), ids(&some[0].children)), (vec!["Work".into()], vec!["server".into()]));
    }
}
