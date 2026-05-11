//! Maps to: dokploy/packages/server/src/utils/docker/compose/ (validation logic)
//!
//! Compose file validation: checks required fields and structure.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::ComposeSpecification;

/// Validation error for compose files.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ValidationError {
    /// No services defined
    #[error("compose file must define at least one service")]
    NoServices,

    /// A service has no image or build
    #[error("service '{name}' must specify either 'image' or 'build'")]
    MissingImageOrBuild {
        /// Service name
        name: String,
    },

    /// Invalid service name
    #[error("invalid service name '{name}': {reason}")]
    InvalidServiceName {
        /// The invalid name
        name: String,
        /// Why it's invalid
        reason: String,
    },
}

/// Validate a compose specification.
///
/// # Errors
///
/// Returns a `Vec<ValidationError>` if any issues are found.
pub fn validate_compose(spec: &ComposeSpecification) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();

    // Must have at least one service
    let Some(services) = &spec.services else {
        return Err(vec![ValidationError::NoServices]);
    };

    if services.is_empty() {
        errors.push(ValidationError::NoServices);
    }

    for (name, svc) in services {
        // Check service name validity
        if name.is_empty() {
            errors.push(ValidationError::InvalidServiceName {
                name: name.clone(),
                reason: "service name cannot be empty".to_string(),
            });
        }

        // Service should have image or build (warning-level, not hard error)
        // In Docker Compose, some services might inherit from extends,
        // so we only warn if both are missing and there's no extends
        if svc.image.is_none() && svc.build.is_none() && svc.extends.is_none() {
            errors.push(ValidationError::MissingImageOrBuild {
                name: name.clone(),
            });
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn valid_compose_passes() {
        let yaml = r#"
services:
  web:
    image: nginx
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn no_services_fails() {
        let yaml = r#"
version: "3.8"
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(errors
            .iter()
            .any(|e| matches!(e, ValidationError::NoServices)));
    }

    #[test]
    fn missing_image_and_build_warns() {
        let yaml = r#"
services:
  broken:
    environment:
      - FOO=bar
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(errors.iter().any(|e| matches!(
            e,
            ValidationError::MissingImageOrBuild { .. }
        )));
    }

    #[test]
    fn extends_without_image_is_valid() {
        let yaml = r#"
services:
  web:
    extends: base
  base:
    image: nginx
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn build_without_image_is_valid() {
        let yaml = r#"
services:
  app:
    build: .
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }
}
