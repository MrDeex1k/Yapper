//! The two Rust clients use different person types but share the poll wire format.
use serde::{Deserialize, Deserializer, de::Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poll<P> {
    pub closed_at: Option<String>,
    pub options: Vec<PollOption<P>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollOption<P> {
    pub text: String,
    pub voters: Vec<P>,
}

#[derive(Deserialize)]
pub struct VoteSaved {
    pub revision: i64,
}

impl<'de, P: Deserialize<'de> + Clone> Deserialize<'de> for Poll<P> {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire<P> {
            closed_at: Option<String>,
            voters: Vec<P>,
            options: Vec<Answer>,
        }
        #[derive(Deserialize)]
        struct Answer {
            text: String,
            voters: Vec<usize>,
        }
        let wire = Wire::<P>::deserialize(decoder)?;
        let mut options = Vec::with_capacity(wire.options.len());
        for answer in wire.options {
            let voters = answer
                .voters
                .into_iter()
                .map(|index| {
                    wire.voters
                        .get(index)
                        .cloned()
                        .ok_or_else(|| D::Error::custom("invalid voter index"))
                })
                .collect::<Result<_, _>>()?;
            options.push(PollOption {
                text: answer.text,
                voters,
            });
        }
        Ok(Self {
            closed_at: wire.closed_at,
            options,
        })
    }
}
