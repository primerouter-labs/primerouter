use crate::domain::error::{
    AttestedWorkerError, AttestedWorkerResult, AttestedWorkerRuntimeStatus,
};
use openssl::x509::X509;
use primerouter_error_contract::ErrorCause;
use sev::Generation;
use sev::firmware::guest::AttestationReport;
use sev::parser::ByteParser;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone)]
pub(super) struct CertificateChain {
    pub ark: String,
    pub ask: String,
    pub vek: String,
}

type CachedChain = Option<(String, CertificateChain)>;
static CACHE: OnceLock<Mutex<CachedChain>> = OnceLock::new();

pub(super) fn certificates(report_bytes: &[u8]) -> AttestedWorkerResult<CertificateChain> {
    tokio::task::block_in_place(|| load_certificates(report_bytes))
}

fn load_certificates(report_bytes: &[u8]) -> AttestedWorkerResult<CertificateChain> {
    let policy = crate::domain::worker_runtime_policy::current()?;
    let connect_timeout =
        Duration::from_millis(policy.document.attestation.certificate_connect_timeout_ms);
    let request_timeout =
        Duration::from_millis(policy.document.attestation.certificate_request_timeout_ms);
    let report = AttestationReport::from_bytes(report_bytes).map_err(kds_error)?;
    let generation = match (report.cpuid_fam_id, report.cpuid_mod_id) {
        (Some(family), Some(model)) => Generation::identify_cpu(family, model),
        _ => Generation::identify_host_generation(),
    }
    .map_err(kds_error)?;
    let product = match generation {
        Generation::Milan => "Milan",
        Generation::Genoa => "Genoa",
        Generation::Turin => "Turin",
        _ => return Err(kds_message("AMD KDS product is unsupported")),
    };
    let chip_id = report
        .chip_id
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let tcb = report.reported_tcb;
    let mut url = format!(
        "https://kdsintf.amd.com/vcek/v1/{product}/{chip_id}?blSPL={}&teeSPL={}&snpSPL={}&ucodeSPL={}",
        tcb.bootloader, tcb.tee, tcb.snp, tcb.microcode,
    );
    if let Some(fmc) = tcb.fmc {
        url.push_str(&format!("&fmcSPL={fmc}"));
    }
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| kds_message("AMD KDS certificate cache lock is poisoned"))?;
    if let Some((_, chain)) = cache.as_ref().filter(|(key, _)| key == &url) {
        return Ok(chain.clone());
    }
    let key = url.clone();
    // A synchronous attestation port may run inside Tokio; create the HTTP runtime on its own thread.
    let chain =
        std::thread::spawn(move || fetch_chain(product, &url, connect_timeout, request_timeout))
            .join()
            .map_err(|_| kds_message("AMD KDS certificate task failed"))?
            .map_err(kds_error)?;
    *cache = Some((key, chain.clone()));
    Ok(chain)
}

fn fetch_chain(
    product: &str,
    url: &str,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<CertificateChain, ErrorCause> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .build()
        .map_err(ErrorCause::source)?;
    let get = |url: &str| -> Result<Vec<u8>, ErrorCause> {
        let response = client
            .get(url)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(ErrorCause::source)?;
        let mut bytes = Vec::new();
        response
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(ErrorCause::source)?;
        if bytes.is_empty() || bytes.len() > 65536 {
            return Err(ErrorCause::message(
                "AMD KDS certificate response size is invalid",
            ));
        }
        Ok(bytes)
    };
    let ca = get(&format!(
        "https://kdsintf.amd.com/vcek/v1/{product}/cert_chain"
    ))?;
    let stack = X509::stack_from_pem(&ca).map_err(ErrorCause::source)?;
    if stack.len() != 2 {
        return Err(ErrorCause::message(
            "AMD KDS certificate chain must contain ASK and ARK",
        ));
    }
    let vek = X509::from_der(&get(url)?).map_err(ErrorCause::source)?;
    let pem = |certificate: &X509| -> Result<String, ErrorCause> {
        String::from_utf8(certificate.to_pem().map_err(ErrorCause::source)?)
            .map_err(ErrorCause::source)
    };
    Ok(CertificateChain {
        ark: pem(&stack[1])?,
        ask: pem(&stack[0])?,
        vek: pem(&vek)?,
    })
}

fn kds_error(error: impl std::error::Error + Send + Sync + 'static) -> AttestedWorkerError {
    AttestedWorkerError::runtime(
        AttestedWorkerRuntimeStatus::SevSnpCertificateChainMissing,
        "fetch AMD SNP certificate chain",
        error,
    )
}

fn kds_message(message: &'static str) -> AttestedWorkerError {
    AttestedWorkerError::runtime_message(
        AttestedWorkerRuntimeStatus::SevSnpCertificateChainMissing,
        "fetch AMD SNP certificate chain",
        message,
    )
}
